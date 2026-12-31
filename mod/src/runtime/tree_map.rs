//! `java.util.TreeMap`, `TreeSet`, `java.util.concurrent.ConcurrentSkipListMap`
//! and `ConcurrentSkipListSet` as JDK 25 runs them.
//!
//! The host kept a tree map's entries in insertion order and found keys by
//! marker: `TreeMap<Integer>` of 5,1,3 iterated `[5, 1, 3]`, and with a record
//! key ordered by one component, `put` of a second key that `compareTo`s as
//! equal added an entry instead of replacing the value. All uncounted.
//!
//! A tree map finds, orders and replaces keys only through `compareTo` (or
//! its comparator), along the path of its red-black tree, so the calls depend
//! on the tree's shape. This module keeps the tree the JDK would have: the
//! `put` walk (an empty map first compares the key with itself, as
//! `addEntryToEmptyMap` does), `fixAfterInsertion`'s recolouring and
//! rotations, `deleteEntry` (a node with two children takes its successor's
//! key) and `fixAfterDeletion`, the `getCeilingEntry`/`getFloorEntry`/
//! `getHigherEntry`/`getLowerEntry` walks, and `buildFromSorted` for a copy
//! of a sorted map or set (balanced, no comparisons). The host's list is the
//! tree's in-order sequence.
//!
//! Answered here: the constructors, `put`/`putIfAbsent`/`get`/`containsKey`/
//! `getOrDefault`/`remove`/`replace`/`containsValue`/`putAll`/`clear`, a
//! set's `add`/`contains`/`remove`/`addAll`, `first*`/`last*`/`poll*`, the
//! `floor`/`ceiling`/`higher`/`lower` lookups and `comparator()`, matched by
//! exact name; `computeIfAbsent`/`computeIfPresent`/`compute`/`merge` and
//! `forEach`, which run their callbacks with the tree put back and throw a
//! `ConcurrentModificationException` when a callback changed its structure
//! (`RedBlackTree::mod_count`). The
//! navigable views (`headMap`, `subSet`, `descendingMap`...) are counted.
//! A key another path added is placed by the next call while the order of its
//! comparisons cannot show (pure keys, natural order); otherwise the tree's
//! order is unknown and a call that shows it is counted.
//!
//! The skip lists keep the same order and are answered from the same tree
//! ([`TreeKind`]). Which keys a skip list compares depends on random numbers in
//! Java, so the tree's own comparisons stand in for them. What only they do
//! (no `null`, walks and `compute*` that meet a change) is in
//! `tree_map/skip_list.rs`.

mod quiet;
pub(crate) mod skip_list;
mod views;

use super::*;
use object_methods::CollectionKind;
use std::collections::HashMap;

/// What a skip list of JDK 25 does with its comparator for one call.
#[derive(Clone, Copy, PartialEq)]
enum Walk {
    /// `doGet`: `get` and what asks through it.
    Get,
    /// The walk down to a key that is not inserted: writes and navigation.
    Find,
    /// The same walk for a key that may be inserted.
    Insert,
}

impl Walk {
    /// Whether a list that has held one key asks exactly once, as the tree does, whatever
    /// levels it drew. `order` is the sought key's against that key.
    fn asks_once(self, order: std::cmp::Ordering) -> bool {
        match order {
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => self == Walk::Get,
            std::cmp::Ordering::Greater => self != Walk::Insert,
        }
    }
}

/// The index levels of a skip list, as far as they are known.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Levels {
    /// Drawn at random by an insertion, or not those of a copy seen being made: how
    /// often JDK 25 asks the comparator then varies, or is not modelled.
    #[default]
    Unknown,
    /// None: copied from a sorted map of three keys at most, with nothing inserted
    /// since. A walk goes from node to node and asks the same on every run.
    Flat,
    /// Copied from a sorted map of four keys, with nothing inserted since: the last key
    /// alone is indexed, and unlinking it asks nothing and leaves the list flat.
    LastOfFour,
}

/// One node: its key and links.
#[derive(Clone, Debug, PartialEq)]
struct Node {
    key: Value,
    /// The tree's `clock` when this key was inserted, and when its value was
    /// last stored: a key removed and added again is another node to a skip
    /// list, and a value stored again fails its compare-and-set.
    made: u64,
    written: u64,
    left: Option<usize>,
    right: Option<usize>,
    parent: Option<usize>,
    red: bool,
}

/// A `TreeMap`'s red-black tree over the keys (the host keeps the values).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RedBlackTree {
    nodes: Vec<Option<Node>>,
    root: Option<usize>,
    /// A key was added by a path that could not place it.
    pub(crate) tainted: bool,
    /// `modCount`: bumped by every insertion and deletion (a value replaced
    /// in place is not structural), so a callback that changed the tree
    /// shows as a different count.
    mod_count: u64,
    /// Bumped by every insertion and every value stored.
    clock: u64,
    /// `clock` at the last insertion.
    last_insertion: u64,
    /// The node of each key, by the key's marker (the first, should a
    /// comparator let one key in twice).
    by_key: HashMap<String, usize>,
    /// For each key deleted since the last insertion, the key that followed
    /// it: where a walk that holds the deleted key goes on.
    followed_by: HashMap<String, Option<String>>,
    /// The host's generation of the list when its keys were this tree's.
    synced: Option<u64>,
    /// The list is a skip list.
    skip: bool,
    /// The index levels, of a skip list.
    levels: Levels,
    /// Whether comparing only answers, as read for keys of one class.
    quiet: std::cell::OnceCell<(Option<String>, bool)>,
    /// How many of `nodes` are in the tree.
    live: usize,
}

impl RedBlackTree {
    pub(crate) fn root_texts<'a>(&'a self, out: &mut Vec<&'a str>) {
        for node in self.nodes.iter().flatten() {
            crate::runtime::heap::visit_value_texts(&node.key, |t| out.push(t));
        }
    }

    /// How many node slots the tree has used (freed ones included).
    pub(crate) fn slots(&self) -> usize {
        self.nodes.len()
    }

    /// No second key was ever inserted.
    fn one_key(&self) -> bool {
        self.mod_count < 2 && self.by_key.len() < 2
    }

    /// The tree's `modCount` (its structure changes with it).
    pub(crate) fn mod_count(&self) -> u64 {
        self.mod_count
    }

    /// Every live node's index by its key's marker (`host_map_entry.rs`'s lookup memo).
    pub(crate) fn index_by_key(&self) -> HashMap<String, usize> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(at, node)| Some((crate::runtime::value_marker(&node.as_ref()?.key), at)))
            .collect()
    }

    /// The key node `index` holds, `None` once the node is freed.
    pub(crate) fn key_at(&self, index: usize) -> Option<&Value> {
        self.nodes.get(index)?.as_ref().map(|node| &node.key)
    }

    fn node(&self, at: usize) -> &Node {
        self.nodes[at].as_ref().expect("a live node")
    }

    fn node_mut(&mut self, at: usize) -> &mut Node {
        self.nodes[at].as_mut().expect("a live node")
    }

    fn left(&self, at: Option<usize>) -> Option<usize> {
        at.and_then(|at| self.node(at).left)
    }

    fn right(&self, at: Option<usize>) -> Option<usize> {
        at.and_then(|at| self.node(at).right)
    }

    fn parent(&self, at: Option<usize>) -> Option<usize> {
        at.and_then(|at| self.node(at).parent)
    }

    /// `colorOf`: `null` is black.
    fn is_red(&self, at: Option<usize>) -> bool {
        at.is_some_and(|at| self.node(at).red)
    }

    fn set_red(&mut self, at: Option<usize>, red: bool) {
        if let Some(at) = at {
            self.node_mut(at).red = red;
        }
    }

    fn new_node(&mut self, key: Value, parent: Option<usize>) -> usize {
        self.mod_count += 1;
        self.clock += 1;
        self.last_insertion = self.clock;
        // An insertion draws levels.
        self.levels = Levels::Unknown;
        self.followed_by.clear();
        self.by_key
            .entry(collection_item_marker(&key))
            .or_insert(self.nodes.len());
        self.live += 1;
        self.nodes.push(Some(Node {
            key,
            made: self.clock,
            written: self.clock,
            left: None,
            right: None,
            parent,
            red: false,
        }));
        self.nodes.len() - 1
    }

    fn first(&self) -> Option<usize> {
        let mut p = self.root?;
        while let Some(left) = self.node(p).left {
            p = left;
        }
        Some(p)
    }

    fn last(&self) -> Option<usize> {
        let mut p = self.root?;
        while let Some(right) = self.node(p).right {
            p = right;
        }
        Some(p)
    }

    /// `successor(t)`.
    fn successor(&self, t: usize) -> Option<usize> {
        if let Some(mut p) = self.node(t).right {
            while let Some(left) = self.node(p).left {
                p = left;
            }
            return Some(p);
        }
        let (mut p, mut ch) = (self.node(t).parent, t);
        while let Some(parent) = p {
            if self.node(parent).right != Some(ch) {
                break;
            }
            ch = parent;
            p = self.node(parent).parent;
        }
        p
    }

    /// The keys in order.
    pub(crate) fn keys(&self) -> Vec<Value> {
        let mut keys = Vec::new();
        let mut at = self.first();
        while let Some(node) = at {
            keys.push(self.node(node).key.clone());
            at = self.successor(node);
        }
        keys
    }

    fn find_marker(&self, marker: &str) -> Option<usize> {
        self.by_key.get(marker).copied()
    }

    /// The node after the deleted key `marker`, when nothing was inserted
    /// since it was deleted.
    fn after_deleted(&self, marker: &str) -> Option<usize> {
        let mut next = self.followed_by.get(marker)?.as_deref();
        // Each step names a later key.
        for _ in 0..=self.followed_by.len() {
            let marker = next?;
            if let Some(node) = self.find_marker(marker) {
                return Some(node);
            }
            next = self.followed_by.get(marker)?.as_deref();
        }
        None
    }

    fn rotate_left(&mut self, p: Option<usize>) {
        let Some(p) = p else { return };
        let r = self.node(p).right.expect("rotateLeft needs a right child");
        let r_left = self.node(r).left;
        self.node_mut(p).right = r_left;
        if let Some(rl) = r_left {
            self.node_mut(rl).parent = Some(p);
        }
        let parent = self.node(p).parent;
        self.node_mut(r).parent = parent;
        match parent {
            None => self.root = Some(r),
            Some(parent) if self.node(parent).left == Some(p) => {
                self.node_mut(parent).left = Some(r)
            }
            Some(parent) => self.node_mut(parent).right = Some(r),
        }
        self.node_mut(r).left = Some(p);
        self.node_mut(p).parent = Some(r);
    }

    fn rotate_right(&mut self, p: Option<usize>) {
        let Some(p) = p else { return };
        let l = self.node(p).left.expect("rotateRight needs a left child");
        let l_right = self.node(l).right;
        self.node_mut(p).left = l_right;
        if let Some(lr) = l_right {
            self.node_mut(lr).parent = Some(p);
        }
        let parent = self.node(p).parent;
        self.node_mut(l).parent = parent;
        match parent {
            None => self.root = Some(l),
            Some(parent) if self.node(parent).right == Some(p) => {
                self.node_mut(parent).right = Some(l)
            }
            Some(parent) => self.node_mut(parent).left = Some(l),
        }
        self.node_mut(l).right = Some(p);
        self.node_mut(p).parent = Some(l);
    }

    /// `fixAfterInsertion(x)`.
    fn fix_after_insertion(&mut self, x: usize) {
        let mut x = Some(x);
        self.set_red(x, true);
        while x.is_some() && x != self.root && self.is_red(self.parent(x)) {
            let grand = self.parent(self.parent(x));
            if self.parent(x) == self.left(grand) {
                let y = self.right(grand);
                if self.is_red(y) {
                    self.set_red(self.parent(x), false);
                    self.set_red(y, false);
                    self.set_red(grand, true);
                    x = grand;
                } else {
                    if x == self.right(self.parent(x)) {
                        x = self.parent(x);
                        self.rotate_left(x);
                    }
                    self.set_red(self.parent(x), false);
                    self.set_red(self.parent(self.parent(x)), true);
                    self.rotate_right(self.parent(self.parent(x)));
                }
            } else {
                let y = self.left(grand);
                if self.is_red(y) {
                    self.set_red(self.parent(x), false);
                    self.set_red(y, false);
                    self.set_red(grand, true);
                    x = grand;
                } else {
                    if x == self.left(self.parent(x)) {
                        x = self.parent(x);
                        self.rotate_right(x);
                    }
                    self.set_red(self.parent(x), false);
                    self.set_red(self.parent(self.parent(x)), true);
                    self.rotate_left(self.parent(self.parent(x)));
                }
            }
        }
        let root = self.root;
        self.set_red(root, false);
    }

    /// `addEntry(key, parent, addToLeft)`.
    fn add_entry(&mut self, key: Value, parent: usize, to_left: bool) {
        let at = self.new_node(key, Some(parent));
        if to_left {
            self.node_mut(parent).left = Some(at);
        } else {
            self.node_mut(parent).right = Some(at);
        }
        self.fix_after_insertion(at);
    }

    /// The value of node `at` was stored.
    fn value_stored(&mut self, at: usize) {
        self.clock += 1;
        self.node_mut(at).written = self.clock;
    }

    /// `deleteEntry(p)`.
    fn delete_entry(&mut self, p: usize) {
        self.mod_count += 1;
        let deleted = collection_item_marker(&self.node(p).key);
        let next = self
            .successor(p)
            .map(|next| collection_item_marker(&self.node(next).key));
        if self.by_key.get(&deleted) == Some(&p) {
            self.by_key.remove(&deleted);
        }
        if let Some(next) = &next
            && self.node(p).left.is_some()
            && self.node(p).right.is_some()
        {
            // The successor's key moves to this node.
            self.by_key.insert(next.clone(), p);
        }
        self.followed_by.insert(deleted.clone(), next);
        self.unlink(p);
        self.live -= 1;
        if self.live > self.by_key.len() {
            // Another node holds an equal key.
            let twin = self.nodes.iter().position(|node| {
                node.as_ref()
                    .is_some_and(|node| collection_item_marker(&node.key) == deleted)
            });
            if let Some(twin) = twin {
                self.by_key.insert(deleted, twin);
            }
        }
    }

    /// `deleteEntry`'s work on the links.
    fn unlink(&mut self, p: usize) {
        let mut p = p;
        if self.node(p).left.is_some() && self.node(p).right.is_some() {
            let s = self
                .successor(p)
                .expect("a node with a right child has a successor");
            let Node {
                key, made, written, ..
            } = self.node(s).clone();
            let node = self.node_mut(p);
            (node.key, node.made, node.written) = (key, made, written);
            p = s;
        }
        let replacement = self.node(p).left.or(self.node(p).right);
        let parent = self.node(p).parent;
        if let Some(replacement) = replacement {
            self.node_mut(replacement).parent = parent;
            match parent {
                None => self.root = Some(replacement),
                Some(parent) if self.node(parent).left == Some(p) => {
                    self.node_mut(parent).left = Some(replacement)
                }
                Some(parent) => self.node_mut(parent).right = Some(replacement),
            }
            let black = !self.node(p).red;
            self.nodes[p] = None;
            if black {
                self.fix_after_deletion(replacement);
            }
        } else if parent.is_none() {
            self.root = None;
            self.nodes[p] = None;
        } else {
            if !self.node(p).red {
                self.fix_after_deletion(p);
            }
            if let Some(parent) = self.node(p).parent {
                if self.node(parent).left == Some(p) {
                    self.node_mut(parent).left = None;
                } else if self.node(parent).right == Some(p) {
                    self.node_mut(parent).right = None;
                }
            }
            self.nodes[p] = None;
        }
    }

    /// `fixAfterDeletion(x)`.
    fn fix_after_deletion(&mut self, x: usize) {
        let mut x = Some(x);
        while x != self.root && !self.is_red(x) {
            if x == self.left(self.parent(x)) {
                let mut sib = self.right(self.parent(x));
                if self.is_red(sib) {
                    self.set_red(sib, false);
                    self.set_red(self.parent(x), true);
                    self.rotate_left(self.parent(x));
                    sib = self.right(self.parent(x));
                }
                if !self.is_red(self.left(sib)) && !self.is_red(self.right(sib)) {
                    self.set_red(sib, true);
                    x = self.parent(x);
                } else {
                    if !self.is_red(self.right(sib)) {
                        self.set_red(self.left(sib), false);
                        self.set_red(sib, true);
                        self.rotate_right(sib);
                        sib = self.right(self.parent(x));
                    }
                    let parent_red = self.is_red(self.parent(x));
                    self.set_red(sib, parent_red);
                    self.set_red(self.parent(x), false);
                    self.set_red(self.right(sib), false);
                    self.rotate_left(self.parent(x));
                    x = self.root;
                }
            } else {
                let mut sib = self.left(self.parent(x));
                if self.is_red(sib) {
                    self.set_red(sib, false);
                    self.set_red(self.parent(x), true);
                    self.rotate_right(self.parent(x));
                    sib = self.left(self.parent(x));
                }
                if !self.is_red(self.right(sib)) && !self.is_red(self.left(sib)) {
                    self.set_red(sib, true);
                    x = self.parent(x);
                } else {
                    if !self.is_red(self.left(sib)) {
                        self.set_red(self.right(sib), false);
                        self.set_red(sib, true);
                        self.rotate_left(sib);
                        sib = self.left(self.parent(x));
                    }
                    let parent_red = self.is_red(self.parent(x));
                    self.set_red(sib, parent_red);
                    self.set_red(self.parent(x), false);
                    self.set_red(self.left(sib), false);
                    self.rotate_right(self.parent(x));
                    x = self.root;
                }
            }
        }
        self.set_red(x, false);
    }

    /// `buildFromSorted`: a balanced tree over `keys` (in order), the nodes
    /// at `computeRedLevel(size)` red.
    fn build_from_sorted(keys: &[Value]) -> Self {
        let mut tree = Self::default();
        if keys.is_empty() {
            return tree;
        }
        let red_level = 31 - (keys.len() as u32 + 1).leading_zeros() as usize;
        tree.root = Some(tree.build(0, 0, keys.len() - 1, red_level, keys));
        tree
    }

    fn build(
        &mut self,
        level: usize,
        lo: usize,
        hi: usize,
        red_level: usize,
        keys: &[Value],
    ) -> usize {
        let mid = (lo + hi) >> 1;
        let left = (lo < mid).then(|| self.build(level + 1, lo, mid - 1, red_level, keys));
        let middle = self.new_node(keys[mid].clone(), None);
        self.node_mut(middle).red = level == red_level;
        if let Some(left) = left {
            self.node_mut(middle).left = Some(left);
            self.node_mut(left).parent = Some(middle);
        }
        if mid < hi {
            let right = self.build(level + 1, mid + 1, hi, red_level, keys);
            self.node_mut(middle).right = Some(right);
            self.node_mut(right).parent = Some(middle);
        }
        middle
    }
}

/// Which navigation walk to run.
#[derive(Clone, Copy, PartialEq)]
enum Nearest {
    Ceiling,
    Floor,
    Higher,
    Lower,
}

fn thrown(class: &str) -> NativeError {
    NativeError::UncaughtException {
        class: class.into(),
        message: None,
        frame: None,
    }
}

/// `((Comparable) k1).compareTo(k2)` with `k1` null: the JDK 25 detailed
/// `NullPointerException` message from `TreeMap.compare` / `TreeSet`'s
/// backing `TreeMap`.
fn tree_null_compare_error() -> NativeError {
    NativeError::UncaughtException {
        class: "java/lang/NullPointerException".into(),
        message: Some(
            "Cannot invoke \"java.lang.Comparable.compareTo(Object)\" because \"k1\" is null"
                .into(),
        ),
        frame: None,
    }
}

/// The views a tree map hands out, which this module does not model.
fn navigable_view(name: &str) -> bool {
    matches!(
        name,
        "headMap"
            | "tailMap"
            | "subMap"
            | "headSet"
            | "tailSet"
            | "subSet"
            | "descendingMap"
            | "descendingKeySet"
            | "descendingSet"
            | "descendingIterator"
            | "navigableKeySet"
    )
}

const NULL: Value = Value::Ref(None);

/// The access flag of a method the compiler made to bridge a generic one.
const ACC_BRIDGE: u16 = 0x0040;

/// The sorted map or set a [`RedBlackTree`] answers for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TreeKind {
    map: bool,
    /// `ConcurrentSkipListMap`/`ConcurrentSkipListSet`: they refuse `null`
    /// whatever the comparator, never throw
    /// `ConcurrentModificationException`, and add the elements of a sorted
    /// source one by one.
    concurrent: bool,
}

const TREE_KINDS: [(&str, TreeKind); 4] = {
    const fn kind(map: bool, concurrent: bool) -> TreeKind {
        TreeKind { map, concurrent }
    }
    [
        ("java/util/TreeMap", kind(true, false)),
        ("java/util/TreeSet", kind(false, false)),
        (
            "java/util/concurrent/ConcurrentSkipListMap",
            kind(true, true),
        ),
        (
            "java/util/concurrent/ConcurrentSkipListSet",
            kind(false, true),
        ),
    ]
};

impl TreeKind {
    fn of(class: &str) -> Option<Self> {
        TREE_KINDS
            .iter()
            .find(|(name, _)| *name == class)
            .map(|(_, kind)| *kind)
    }

    fn class(self) -> &'static str {
        TREE_KINDS
            .iter()
            .find(|(_, kind)| *kind == self)
            .map_or("", |(name, _)| *name)
    }
}

/// Whether `class` is a set that keeps its elements sorted (`TreeSet`,
/// `ConcurrentSkipListSet`).
pub(crate) fn is_sorted_set(class: &str) -> bool {
    TreeKind::of(class).is_some_and(|kind| !kind.map)
}

impl<H: Host> Runtime<'_, H> {
    /// Sorted map/set family of `value`, or a jar subclass's row of one.
    pub(crate) fn is_sorted_collection(&self, value: &Value) -> bool {
        self.tree_kind(value).is_some()
    }

    /// Whether comparing `key` with `comparator`, `None` for the natural
    /// order, runs nothing a jar can see (`quiet.rs`).
    pub(crate) fn comparison_only_answers(&self, comparator: Option<&Value>, key: &Value) -> bool {
        quiet::Quiet::new(self).order(comparator, key)
    }

    pub(crate) fn is_skip_list(&self, value: &Value) -> bool {
        self.tree_kind(value).is_some_and(|kind| kind.concurrent)
    }

    fn tree_kind(&self, value: &Value) -> Option<TreeKind> {
        TreeKind::of(self.host_collection_class(value)?.as_str())
    }

    /// Whether `value` is a tree or skip-list map the host holds in natural
    /// order. A view of one, or any other sorted map, is not known to be.
    pub(crate) fn is_naturally_ordered_map(&self, value: &Value) -> bool {
        self.tree_kind(value).is_some_and(|tree| tree.map)
            && expect_ref(value).is_some_and(|map| self.host.collection_comparator(map).is_none())
    }

    /// `compare(a, b)`: the comparator, or `a.compareTo(b)`.
    fn tree_compare(
        &mut self,
        comparator: &Option<Value>,
        a: &Value,
        b: &Value,
    ) -> Result<i32, NativeError> {
        // `addEntryToEmptyMap` / a nearest-key walk compares the null key
        // with itself: `((Comparable) null).compareTo(...)` throws the JDK's
        // detailed message about the receiver being null.
        if comparator.is_none() && *a == Value::Ref(None) {
            return Err(tree_null_compare_error());
        }
        if let Some(order) = self.compare_by_class(comparator.as_ref(), a, b)? {
            return Ok(order);
        }
        self.ordered_compare(comparator, a, b)
    }

    /// `compare` of a comparator that is an object of a jar class
    /// (`class ByLength implements Comparator<String>`). `Ok(None)`: it is
    /// something else.
    fn compare_by_class(
        &mut self,
        comparator: Option<&Value>,
        a: &Value,
        b: &Value,
    ) -> Result<Option<i32>, NativeError> {
        let compare = MethodRef {
            owner: "java/util/Comparator".into(),
            name: "compare".into(),
            descriptor: "(Ljava/lang/Object;Ljava/lang/Object;)I".into(),
        };
        let Some(comparator) = comparator.filter(|it| self.interpreted_object_class(it).is_some())
        else {
            return Ok(None);
        };
        let Some((owner, true)) = self.dispatch_owner(&compare, 0xb9, Some(comparator)) else {
            return Ok(None);
        };
        for (value, class) in [a, b].into_iter().zip(self.compared_classes(&owner)) {
            match self.platform_value_is(value, &class) {
                Some(true) => {}
                Some(false) => {
                    let own = class_of_value(value).unwrap_or_else(|| "java/lang/String".into());
                    return Err(crate::runtime::checkcast::class_cast_exception(&own, &class));
                }
                None => return Ok(None),
            }
        }
        let args = [a.clone(), b.clone()];
        let comparator = Some(comparator.clone());
        match self.invoke(
            &owner,
            &compare.name,
            &compare.descriptor,
            comparator,
            &args,
        )? {
            Value::Int(order) => Ok(Some(order)),
            other => Err(NativeError::Metadata(format!(
                "{owner}.compare answered {}",
                describe_value(&other)
            ))),
        }
    }

    /// The classes `owner`'s bridge `compare(Object, Object)` casts its
    /// arguments to; none when `compare` takes objects.
    fn compared_classes(&self, owner: &str) -> Vec<String> {
        let Some(file) = self.class(owner) else {
            return Vec::new();
        };
        let typed: Vec<&str> = file
            .methods
            .iter()
            .filter(|method| method.name == "compare" && method.access & ACC_BRIDGE == 0)
            .filter_map(|method| method.descriptor.strip_suffix(")I")?.strip_prefix("(L"))
            .collect();
        let bridged = file
            .methods
            .iter()
            .any(|method| method.name == "compare" && method.access & ACC_BRIDGE != 0);
        match typed.as_slice() {
            [one] if bridged => one
                .trim_end_matches(';')
                .split(";L")
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Whether a string or a box is a `class`; any other value's own cast
    /// decides (`Some(true)`). `None`: not known.
    fn platform_value_is(&self, value: &Value, class: &str) -> Option<bool> {
        if self.equality_of(value) != object_methods::Equality::Platform {
            return Some(true);
        }
        if self.class(class).is_some() {
            // No jar class is a supertype of a string or a box.
            return Some(false);
        }
        let own = match value {
            Value::Ref(_) => "java/lang/String".to_owned(),
            _ => class_of_value(value)?,
        };
        crate::runtime::host_ref::ClassHierarchy::is_instance(&crate::runtime::host_ref::JdkHierarchy, &own, class)
    }

    /// The `put` walk: `Ok(Err(node))` for an equal key, `Ok(Ok((parent,
    /// left)))` for where a new key goes (`None` parent: an empty tree).
    #[allow(clippy::type_complexity)]
    fn tree_search(
        &mut self,
        tree: &RedBlackTree,
        comparator: &Option<Value>,
        key: &Value,
        walk: Walk,
    ) -> Result<Result<Option<(usize, bool)>, usize>, NativeError> {
        let Some(mut t) = tree.root else {
            return Ok(Ok(None));
        };
        if comparator.is_none() && *key == Value::Ref(None) {
            return Err(thrown("java/lang/NullPointerException"));
        }
        loop {
            let cmp = self.tree_step(tree, comparator, key, t, walk)?;
            let next = match cmp.cmp(&0) {
                std::cmp::Ordering::Less => tree.node(t).left,
                std::cmp::Ordering::Greater => tree.node(t).right,
                std::cmp::Ordering::Equal => return Ok(Err(t)),
            };
            match next {
                Some(next) => t = next,
                None => return Ok(Ok(Some((t, cmp < 0)))),
            }
        }
    }

    /// `getEntry(key)`.
    fn tree_get(
        &mut self,
        tree: &RedBlackTree,
        comparator: &Option<Value>,
        key: &Value,
        walk: Walk,
    ) -> Result<Option<usize>, NativeError> {
        if tree.root.is_none() {
            if comparator.is_none() {
                if *key == Value::Ref(None) {
                    return Err(thrown("java/lang/NullPointerException"));
                }
                // `TreeMap.getEntry` casts the key before it looks at the root; a skip
                // list asks nothing.
                if !tree.skip && !self.java_instance_of(key, "java/lang/Comparable")? {
                    self.tree_compare(comparator, key, key)?;
                }
            }
            return Ok(None);
        }
        Ok(self.tree_search(tree, comparator, key, walk)?.err())
    }

    /// The `getCeilingEntry`/`getFloorEntry`/`getHigherEntry`/
    /// `getLowerEntry` walks.
    fn tree_nearest(
        &mut self,
        tree: &RedBlackTree,
        comparator: &Option<Value>,
        key: &Value,
        nearest: Nearest,
    ) -> Result<Option<usize>, NativeError> {
        let mut p = tree.root;
        while let Some(at) = p {
            let cmp = self.tree_step(tree, comparator, key, at, Walk::Find)?;
            // Go left when the key is below this node (or not above it, for
            // `higher`), right when above (or not below it, for `lower`).
            let go_left = match nearest {
                Nearest::Ceiling => cmp < 0,
                Nearest::Higher => cmp < 0,
                Nearest::Floor => cmp < 0,
                Nearest::Lower => cmp <= 0,
            };
            let go_right = match nearest {
                Nearest::Ceiling => cmp > 0,
                Nearest::Higher => cmp >= 0,
                Nearest::Floor => cmp > 0,
                Nearest::Lower => cmp > 0,
            };
            let upward = matches!(nearest, Nearest::Ceiling | Nearest::Higher);
            if go_left {
                match tree.node(at).left {
                    Some(left) => p = Some(left),
                    // Ceiling/higher: this node. Floor/lower: the first
                    // ancestor this subtree is right of.
                    None if upward => return Ok(Some(at)),
                    None => return Ok(Self::climb(tree, at, true)),
                }
            } else if go_right {
                match tree.node(at).right {
                    Some(right) => p = Some(right),
                    None if upward => return Ok(Self::climb(tree, at, false)),
                    None => return Ok(Some(at)),
                }
            } else {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    /// Climb while the child is its parent's left (`from_left`) or right
    /// child; the parent reached, if any.
    fn climb(tree: &RedBlackTree, at: usize, from_left: bool) -> Option<usize> {
        let (mut parent, mut ch) = (tree.node(at).parent, at);
        while let Some(p) = parent {
            let side = if from_left {
                tree.node(p).left
            } else {
                tree.node(p).right
            };
            if side != Some(ch) {
                break;
            }
            ch = p;
            parent = tree.node(p).parent;
        }
        parent
    }

    /// The tree of `value`, built from the host's list (in its order, as
    /// `buildFromSorted` would) when this runtime did not see it built.
    pub(crate) fn take_tree(&mut self, marker: &str, entries: &[Value], map: bool) -> RedBlackTree {
        self.host.take_red_black_tree(marker).unwrap_or_else(|| {
            let step = if map { 2 } else { 1 };
            let keys: Vec<Value> = entries.iter().step_by(step).cloned().collect();
            RedBlackTree::build_from_sorted(&keys)
        })
    }

    /// [`Self::resync_tree`], unless the list is as the tree last left it.
    /// A key another path added at the end of the host's list
    /// (`list.forEach(set::add)`) is moved to its place there. Whether the
    /// list changed.
    fn sync_tree(
        &mut self,
        receiver: &Value,
        marker: &str,
        tree: &mut RedBlackTree,
        comparator: &Option<Value>,
        entries: &[Value],
        map: bool,
    ) -> Result<bool, NativeError> {
        tree.skip = self.is_skip_list(receiver);
        let generation = self.host.collection_generation(marker);
        if generation.is_some() && generation == tree.synced {
            return Ok(false);
        }
        let before = tree.mod_count;
        let synced = self.resync_tree(tree, comparator, entries, map);
        if tree.tainted {
            return synced.map(|()| false);
        }
        let moved = tree.mod_count != before;
        if moved {
            self.write_tree(receiver, tree, map, &tree_values(entries, map));
        } else {
            tree.synced = generation;
        }
        synced.map(|()| moved)
    }

    /// Reconcile the tree with the host's list (entries another path added
    /// or removed): removed keys are deleted, an added key is placed while
    /// its comparisons cannot show (pure keys, natural order), else the
    /// tree's order is unknown.
    pub(crate) fn resync_tree(
        &mut self,
        tree: &mut RedBlackTree,
        comparator: &Option<Value>,
        entries: &[Value],
        map: bool,
    ) -> Result<(), NativeError> {
        let step = if map { 2 } else { 1 };
        let keys: Vec<&Value> = entries.iter().step_by(step).collect();
        let present: std::collections::BTreeSet<String> =
            keys.iter().map(|key| collection_item_marker(key)).collect();
        for key in tree.keys() {
            let marker = collection_item_marker(&key);
            if !present.contains(&marker)
                && let Some(node) = tree.find_marker(&marker)
            {
                tree.delete_entry(node);
            }
        }
        for key in keys {
            if tree.find_marker(&collection_item_marker(key)).is_some() {
                continue;
            }
            // Only a string's or a box's `compareTo` runs unobserved.
            if comparator.is_some() || self.equality_of(key) != object_methods::Equality::Platform {
                tree.tainted = true;
                continue;
            }
            match self.tree_search(tree, comparator, key, Walk::Insert)? {
                Ok(None) => tree.root = Some(tree.new_node(key.clone(), None)),
                Ok(Some((parent, left))) => tree.add_entry(key.clone(), parent, left),
                Err(_) => tree.tainted = true,
            }
        }
        Ok(())
    }

    /// Write the host's list in the tree's order, with `values` (by key
    /// marker) for a map.
    fn write_tree(
        &mut self,
        receiver: &Value,
        tree: &mut RedBlackTree,
        map: bool,
        values: &BTreeMap<String, Value>,
    ) {
        let mut entries = Vec::new();
        for key in tree.keys() {
            if map {
                let value = values
                    .get(&collection_item_marker(&key))
                    .cloned()
                    .unwrap_or(Value::Ref(None));
                entries.extend([key, value]);
            } else {
                entries.push(key);
            }
        }
        self.host.replace_mutable_collection(receiver, entries);
        tree.synced =
            expect_ref(receiver).and_then(|marker| self.host.collection_generation(marker));
        // `TreeMap`'s views follow it through `mod_count.rs`.
        if self
            .tree_kind(receiver)
            .is_some_and(|kind| kind.map && kind.concurrent)
            && let Some(marker) = expect_ref(receiver).cloned()
        {
            self.refresh_map_views(&marker);
        }
    }

    /// The comparator of a sorted map; `None` is the natural order's too.
    fn map_comparator(&self, map: &Value) -> Option<Value> {
        self.tree_kind(map)
            .and_then(|_| self.host.collection_comparator(expect_ref(map)?))
    }

    /// Whether [`Self::sorted_map_equals`] compares `map` with `other`: by
    /// `get`, as `AbstractMap.equals` does, or as a skip list does.
    pub(crate) fn compares_as_sorted(&self, map: &Value, other: &Value) -> bool {
        let is_map = |value: &Value| self.host_collection_kind(value) == Some(CollectionKind::Map);
        if !is_map(map) || !is_map(other) {
            return false;
        }
        // `AbstractMap.equals`: `TreeMap`'s, and a hash map's of a map whose
        // comparator may take one key for another.
        let abstract_equals = match self.host_collection_class(map).as_deref() {
            Some("java/util/TreeMap") => true,
            // These have an `equals` of their own.
            Some(
                "java/util/IdentityHashMap"
                | "java/util/EnumMap"
                | "java/util/concurrent/ConcurrentHashMap",
            ) => false,
            Some("java/util/HashMap" | "java/util/LinkedHashMap") => {
                self.tree_kind(other).is_some()
            }
            // Any other map, `Map.of` and `Hashtable` among them.
            _ => self.map_comparator(other).is_some(),
        };
        self.is_skip_list(map) || abstract_equals
    }

    /// `equals` between two maps when one is sorted: each key is asked of the
    /// other map (`get`), so a key that only compares equal is found.
    /// `Ok(None)`: not such a pair.
    pub(crate) fn sorted_map_equals(
        &mut self,
        map: &Value,
        other: &Value,
    ) -> Result<Option<bool>, NativeError> {
        if !self.compares_as_sorted(map, other) {
            return Ok(None);
        }
        let concurrent = self.is_skip_list(map);
        if map == other {
            return Ok(Some(true));
        }
        let ours = self.map_comparator(map);
        let marks =
            |this: &Self| [map, other].map(|side| this.host.collection_generation(marker_of(side)));
        let before = marks(self);
        let equal = if !concurrent {
            self.collection_elements(map)?.len() == self.collection_elements(other)?.len()
                && self.map_holds(other, map, true)?
        } else if self.tree_kind(other).is_some() && ours == self.map_comparator(other) {
            self.skip_map_equals_sorted(map, other, &ours)?
        } else {
            self.map_holds(map, other, false)? && self.map_holds(other, map, false)?
        };
        if equal && marks(self) != before {
            // `equals` wrote to one of them while it was walked, which may
            // have added what tells them apart.
            self.host.unknown_operand_call(&map_equals())?;
        }
        Ok(Some(equal))
    }

    /// Whether `map` answers `entries_of`'s value for each of its keys. The
    /// value of `entries_of` runs `equals` for `AbstractMap` (`own_value`), the
    /// value found in `map` for a skip list. A key `map` cannot compare is not
    /// in it.
    fn map_holds(
        &mut self,
        map: &Value,
        entries_of: &Value,
        own_value: bool,
    ) -> Result<bool, NativeError> {
        let refused = |error: &NativeError| {
            matches!(error, NativeError::UncaughtException { class, .. }
                if matches!(class.as_str(),
                    "java/lang/ClassCastException" | "java/lang/NullPointerException"))
        };
        let ask = |this: &mut Self, name: &str, descriptor: &str, key: &Value| {
            let site = crate::runtime::jdk_call::Site::Interface;
            let key = std::slice::from_ref(key);
            this.call_virtual(site, "java/util/Map", name, descriptor, map, key)
        };
        let entries = self.collection_elements(entries_of)?;
        // In which order a jar's `equals` runs shows.
        if entries.len() > 2
            && entries
                .iter()
                .any(|value| self.equality_of(value) != object_methods::Equality::Platform)
            && !self.iteration_order_known(entries_of)
        {
            self.host.unknown_operand_call(&map_equals())?;
        }
        for pair in entries.chunks(2) {
            let [key, value] = pair else { continue };
            let equal =
                ask(self, "get", "(Ljava/lang/Object;)Ljava/lang/Object;", key).and_then(|found| {
                    match (value, &found) {
                        (Value::Ref(None), Value::Ref(None)) if own_value => {
                            ask(self, "containsKey", "(Ljava/lang/Object;)Z", key)
                                .map(|found| found != Value::Int(0))
                        }
                        (Value::Ref(None), _) | (_, Value::Ref(None)) if !own_value => Ok(false),
                        (Value::Ref(None), _) => Ok(false),
                        _ if own_value => self.java_equals(value, &found),
                        _ => self.java_equals(&found, value),
                    }
                });
            match equal {
                Ok(true) => {}
                Ok(false) => return Ok(false),
                Err(error) if refused(&error) => return Ok(false),
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }

    /// A skip list and a sorted map with the same comparator: one walk over
    /// both.
    fn skip_map_equals_sorted(
        &mut self,
        map: &Value,
        other: &Value,
        comparator: &Option<Value>,
    ) -> Result<bool, NativeError> {
        let ours = self.collection_elements(map)?;
        let theirs = self.collection_elements(other)?;
        for (own, their) in ours.chunks(2).zip(theirs.chunks(2)) {
            let same = match self.tree_compare(comparator, &own[0], &their[0]) {
                Ok(order) => order == 0,
                Err(NativeError::UncaughtException { class, .. })
                    if class == "java/lang/ClassCastException" =>
                {
                    false
                }
                Err(error) => return Err(error),
            };
            if !same || their[1] == Value::Ref(None) || !self.java_equals(&their[1], &own[1])? {
                return Ok(false);
            }
        }
        Ok(ours.len() == theirs.len())
    }

    /// `TreeMap`/`TreeSet` members. `Ok(None)` leaves the call to the rest of
    /// the dispatch.
    pub(crate) fn invoke_tree_collection(
        &mut self,
        r: &MethodRef,
        opcode: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(receiver) = receiver.filter(|_| matches!(opcode, 0xb6 | 0xb7 | 0xb9)) else {
            return Ok(None);
        };
        if r.name == "<init>" {
            return match TreeKind::of(r.owner.as_str()) {
                Some(kind) => self.construct_tree(receiver, kind, &r.descriptor, args),
                None => Ok(None),
            };
        }
        if let ("equals", "(Ljava/lang/Object;)Z", [other]) =
            (r.name.as_str(), r.descriptor.as_str(), args)
            && let Some(equal) = self.sorted_map_equals(receiver, other)?
        {
            return Ok(Some(Value::Int(i32::from(equal))));
        }
        if let ("equals", "(Ljava/lang/Object;)Z", [other]) =
            (r.name.as_str(), r.descriptor.as_str(), args)
            && let Some(equal) = self.skip_set_equals(r, receiver, other)?
        {
            return Ok(Some(equal));
        }
        let Some(kind) = self.tree_kind(receiver) else {
            return Ok(None);
        };
        let Some(marker) = expect_ref(receiver).cloned() else {
            return Ok(None);
        };
        if kind.concurrent
            && let Some(answer) = skip_list::null_argument(kind.map, &r.name, args)
        {
            return answer.map(Some);
        }
        if navigable_view(&r.name) {
            // `headMap(null)` / `tailMap(null)` / `headSet(null)` /
            // `tailSet(null)` with natural order compare the null bound with
            // itself and throw before the view exists.
            if matches!(
                r.name.as_str(),
                "headMap" | "tailMap" | "headSet" | "tailSet"
            ) && args.len() == 1
                && args[0] == Value::Ref(None)
                && self.host.collection_comparator(&marker).is_none()
            {
                return Err(tree_null_compare_error());
            }
            return self.host.unknown_operand_call(r).map(|_| None);
        }
        if let Some(callback) = TreeCallback::of(kind.map, r) {
            return self.tree_callback_member(r, receiver, &marker, kind, callback, args);
        }
        let entries = self.collection_elements(receiver)?;
        let comparator = self.host.collection_comparator(&marker);
        let mut tree = self.take_tree(&marker, &entries, kind.map);
        let result = self
            .sync_tree(
                receiver,
                &marker,
                &mut tree,
                &comparator,
                &entries,
                kind.map,
            )
            .and_then(|_| {
                self.tree_member(r, receiver, kind, &mut tree, &comparator, entries, args)
            });
        self.host.store_red_black_tree(&marker, tree);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn tree_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        kind: TreeKind,
        tree: &mut RedBlackTree,
        comparator: &Option<Value>,
        entries: Vec<Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let map = kind.map;
        let step = if map { 2 } else { 1 };
        let mut values = tree_values(&entries, map);
        let value_of = |values: &BTreeMap<String, Value>, key: &Value| {
            values
                .get(&collection_item_marker(key))
                .cloned()
                .unwrap_or(Value::Ref(None))
        };
        let key_of = |tree: &RedBlackTree, node: Option<usize>| {
            node.map_or(Value::Ref(None), |node| tree.node(node).key.clone())
        };
        let boolean = |flag: bool| Some(Value::Int(i32::from(flag)));
        let name = r.name.as_str();
        if tree.tainted {
            // Keys this tree could not place: the host answers, counted.
            return self.host.unknown_operand_call(r).map(|_| None);
        }
        let before = (tree.mod_count, tree.clock);
        let answer = match (map, name, args) {
            (true, "put" | "putIfAbsent", [key, value]) | (false, "add", [key @ value]) => {
                let value = if map { value.clone() } else { Value::Int(1) };
                match self.tree_search(tree, comparator, key, Walk::Insert)? {
                    Ok(None) => {
                        // `addEntryToEmptyMap`: `compare(key, key)` first.
                        self.tree_compare(comparator, key, key)?;
                        tree.root = Some(tree.new_node(key.clone(), None));
                        values.insert(collection_item_marker(key), value);
                        if map { Value::Ref(None) } else { Value::Int(1) }
                    }
                    Ok(Some((parent, left))) => {
                        tree.add_entry(key.clone(), parent, left);
                        values.insert(collection_item_marker(key), value);
                        if map { Value::Ref(None) } else { Value::Int(1) }
                    }
                    Err(node) => {
                        let stored = tree.node(node).key.clone();
                        let old = value_of(&values, &stored);
                        if map && (name == "put" || old == Value::Ref(None)) {
                            tree.value_stored(node);
                            values.insert(collection_item_marker(&stored), value);
                        }
                        if map { old } else { Value::Int(0) }
                    }
                }
            }
            (true, "get" | "containsKey", [key]) | (false, "contains", [key]) => {
                let found = self.tree_get(tree, comparator, key, Walk::Get)?;
                match (name, found) {
                    ("get", Some(node)) => value_of(&values, &tree.node(node).key.clone()),
                    ("get", None) => Value::Ref(None),
                    (_, found) => Value::Int(i32::from(found.is_some())),
                }
            }
            (true, "getOrDefault", [key, default]) => {
                // `Map.getOrDefault`: `get`, then `containsKey` for a null. A skip
                // list, which holds no null, walks once.
                let found = self.tree_get(tree, comparator, key, Walk::Get)?;
                let value = found.map_or(Value::Ref(None), |node| {
                    value_of(&values, &tree.node(node).key.clone())
                });
                if value != Value::Ref(None) {
                    value
                } else if !kind.concurrent
                    && self.tree_get(tree, comparator, key, Walk::Get)?.is_some()
                {
                    Value::Ref(None)
                } else {
                    default.clone()
                }
            }
            // `Map.remove(key, value)` reads `get(key)` first and `replace(key,
            // old, new)` calls `getEntry(key)`: a null key is the same
            // `requireNonNull` failure as `get(null)`.
            (true, "remove", [key, _]) | (true, "replace", [key, _, _])
                if comparator.is_none() && *key == Value::Ref(None) =>
            {
                return Err(thrown("java/lang/NullPointerException"));
            }
            // `TreeMap` has `Map.remove(key, value)`: `get`, `containsKey` for
            // a null, then `remove`. A skip list walks once.
            (true, "remove", [key, value]) => {
                let found = self.tree_get(tree, comparator, key, Walk::Find)?;
                let stored = found.map_or(Value::Ref(None), |node| {
                    value_of(&values, &tree.node(node).key.clone())
                });
                let before = self.host.collection_generation(marker_of(receiver));
                let equal = match (kind.concurrent, &stored) {
                    (true, _) => found.is_some() && self.java_equals(value, &stored)?,
                    (false, Value::Ref(None)) => {
                        *value == Value::Ref(None)
                            && self.tree_get(tree, comparator, key, Walk::Find)?.is_some()
                    }
                    (false, _) => self.java_equals(&stored, value)?,
                };
                if equal && self.host.collection_generation(marker_of(receiver)) != before {
                    // `equals` wrote to the map: this tree is stale.
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                let doomed = match (equal, kind.concurrent) {
                    (false, _) => None,
                    (true, true) => found,
                    (true, false) => self.tree_get(tree, comparator, key, Walk::Find)?,
                };
                if let Some(node) = doomed {
                    values.remove(&collection_item_marker(&tree.node(node).key.clone()));
                    tree.delete_entry(node);
                }
                Value::Int(i32::from(doomed.is_some()))
            }
            (true, "replace", [key, old, new]) => {
                let found = self.tree_get(tree, comparator, key, Walk::Find)?;
                let mut replaced = false;
                if let Some(node) = found {
                    let stored_key = tree.node(node).key.clone();
                    let stored = value_of(&values, &stored_key);
                    let before = self.host.collection_generation(marker_of(receiver));
                    replaced = if *old == Value::Ref(None) {
                        stored == Value::Ref(None)
                    } else {
                        self.java_equals(old, &stored)?
                    };
                    if replaced && self.host.collection_generation(marker_of(receiver)) != before {
                        return self.count_and_taint_collection(r, receiver).map(Some);
                    }
                    if replaced {
                        tree.value_stored(node);
                        values.insert(collection_item_marker(&stored_key), new.clone());
                    }
                }
                Value::Int(i32::from(replaced))
            }
            (_, "remove", [key]) if r.descriptor.ends_with(")Ljava/lang/Object;") || !map => {
                match self.tree_get(tree, comparator, key, Walk::Find)? {
                    Some(node) => {
                        let stored = tree.node(node).key.clone();
                        let old = values
                            .remove(&collection_item_marker(&stored))
                            .unwrap_or(Value::Ref(None));
                        tree.delete_entry(node);
                        if map { old } else { Value::Int(1) }
                    }
                    None if map => Value::Ref(None),
                    None => Value::Int(0),
                }
            }
            (true, "replace", [key, value]) if r.descriptor.ends_with(")Ljava/lang/Object;") => {
                match self.tree_get(tree, comparator, key, Walk::Find)? {
                    Some(node) => {
                        let stored = tree.node(node).key.clone();
                        tree.value_stored(node);
                        values
                            .insert(collection_item_marker(&stored), value.clone())
                            .unwrap_or(Value::Ref(None))
                    }
                    None => Value::Ref(None),
                }
            }
            (true, "containsValue", [wanted]) => {
                // `valEquals(value, e.value)` in key order.
                let before = self.host.collection_generation(marker_of(receiver));
                let mut found = false;
                for key in tree.keys() {
                    // Java walks the live map: past a write, these values are stale.
                    if self.host.collection_generation(marker_of(receiver)) != before {
                        break;
                    }
                    let stored = value_of(&values, &key);
                    let equal = if *wanted == Value::Ref(None) {
                        stored == Value::Ref(None)
                    } else {
                        self.java_equals(wanted, &stored)?
                    };
                    if equal {
                        found = true;
                        break;
                    }
                }
                // Java also meets what `equals` wrote; these values are those before.
                if !found && self.host.collection_generation(marker_of(receiver)) != before {
                    return self.count_and_taint_collection(r, receiver).map(Some);
                }
                Value::Int(i32::from(found))
            }
            (_, "clear", []) => {
                *tree = RedBlackTree {
                    mod_count: tree.mod_count + 1,
                    clock: tree.clock,
                    last_insertion: tree.last_insertion,
                    ..RedBlackTree::default()
                };
                values.clear();
                Value::Void
            }
            (_, "comparator", []) => comparator.clone().unwrap_or(Value::Ref(None)),
            (true, "firstKey" | "lastKey", []) | (false, "first" | "last", []) => {
                let node = if matches!(name, "firstKey" | "first") {
                    tree.first()
                } else {
                    tree.last()
                };
                match node {
                    Some(node) => tree.node(node).key.clone(),
                    None => return Err(thrown("java/util/NoSuchElementException")),
                }
            }
            (true, "firstEntry" | "lastEntry" | "pollFirstEntry" | "pollLastEntry", [])
            | (false, "pollFirst" | "pollLast", []) => {
                // Exact names: `firstEntry` has a lowercase `f`.
                let node = if matches!(name, "firstEntry" | "pollFirstEntry" | "pollFirst") {
                    tree.first()
                } else {
                    tree.last()
                };
                let Some(node) = node else {
                    return Ok(Some(Value::Ref(None)));
                };
                let key = tree.node(node).key.clone();
                let value = value_of(&values, &key);
                if matches!(
                    name,
                    "pollFirstEntry" | "pollLastEntry" | "pollFirst" | "pollLast"
                ) {
                    // Unlinking what was taken may compare, once there are levels.
                    let silent = match tree.levels {
                        Levels::Unknown => tree.one_key(),
                        Levels::Flat => true,
                        Levels::LastOfFour => {
                            tree.live == 4 && matches!(name, "pollLastEntry" | "pollLast")
                        }
                    };
                    if !silent {
                        self.note_skip_order(tree, comparator, &key)?;
                    } else if tree.levels == Levels::LastOfFour {
                        tree.levels = Levels::Flat;
                    }
                    values.remove(&collection_item_marker(&key));
                    tree.delete_entry(node);
                }
                if map {
                    // `exportEntry`: an immutable snapshot, new each call.
                    self.host.mint_map_entry(
                        None,
                        &key,
                        &value,
                        crate::runtime::host_map_entry::EntryMade::Snapshot,
                    )
                } else {
                    key
                }
            }
            (
                true,
                "ceilingKey" | "floorKey" | "higherKey" | "lowerKey" | "ceilingEntry"
                | "floorEntry" | "higherEntry" | "lowerEntry",
                [key],
            )
            | (false, "ceiling" | "floor" | "higher" | "lower", [key]) => {
                let nearest = match name {
                    "ceilingKey" | "ceilingEntry" | "ceiling" => Nearest::Ceiling,
                    "floorKey" | "floorEntry" | "floor" => Nearest::Floor,
                    "higherKey" | "higherEntry" | "higher" => Nearest::Higher,
                    _ => Nearest::Lower,
                };
                let node = self.tree_nearest(tree, comparator, key, nearest)?;
                let found = key_of(tree, node);
                if matches!(
                    name,
                    "ceilingEntry" | "floorEntry" | "higherEntry" | "lowerEntry"
                ) {
                    match node {
                        Some(_) => self.host.mint_map_entry(
                            None,
                            &found,
                            &value_of(&values, &found),
                            crate::runtime::host_map_entry::EntryMade::Snapshot,
                        ),
                        None => Value::Ref(None),
                    }
                } else {
                    found
                }
            }
            (true, "putAll", [source]) | (false, "addAll", [source]) => {
                let source = source.clone();
                if self.host_collection_kind(&source).is_none() {
                    return Ok(None);
                }
                let incoming = self.collection_elements(&source)?;
                let sorted_source = self.tree_kind(&source).is_some_and(|src| src.map == map)
                    && self
                        .host
                        .collection_comparator(expect_ref(&source).map_or("", |m| m.as_str()))
                        == *comparator;
                if !kind.concurrent && tree.root.is_none() && !incoming.is_empty() && sorted_source
                {
                    // `buildFromSorted`/`addAllForTreeSet`: no comparisons.
                    let keys: Vec<Value> = incoming.iter().step_by(step).cloned().collect();
                    let built = RedBlackTree::build_from_sorted(&keys);
                    *tree = RedBlackTree {
                        mod_count: tree.mod_count + built.mod_count,
                        clock: tree.clock + built.clock,
                        last_insertion: tree.clock + built.clock,
                        ..built
                    };
                    for chunk in incoming.chunks(step) {
                        values.insert(
                            collection_item_marker(&chunk[0]),
                            chunk.get(1).cloned().unwrap_or(Value::Int(1)),
                        );
                    }
                    if map { Value::Void } else { Value::Int(1) }
                } else {
                    if incoming.contains(&NULL)
                        && kind.concurrent
                        && !self.iteration_order_known(&source)
                    {
                        // Which entries come before the `null` is not known.
                        return self.host.unknown_operand_call(r).map(|_| None);
                    }
                    let changed =
                        match self.tree_put_each(kind, tree, comparator, &mut values, &incoming) {
                            Ok(changed) => changed,
                            Err(error) => {
                                // The entries before the one it stopped at are in.
                                self.write_tree(receiver, tree, map, &values);
                                if !self.iteration_order_known(&source) {
                                    self.host.unknown_operand_call(r)?;
                                }
                                return Err(error);
                            }
                        };
                    if map {
                        Value::Void
                    } else {
                        Value::Int(i32::from(changed))
                    }
                }
            }
            (false, "containsAll" | "removeAll" | "retainAll", [other])
                if r.descriptor == "(Ljava/util/Collection;)Z" =>
            {
                match self.tree_set_bulk(r, kind, tree, comparator, &mut values, other) {
                    Ok(Some(answer)) => answer,
                    Ok(None) => return Ok(None),
                    Err(error) => {
                        // The elements removed before it stopped are gone.
                        self.write_tree(receiver, tree, map, &values);
                        return Err(error);
                    }
                }
            }
            (false, "equals", [other]) if r.descriptor == "(Ljava/lang/Object;)Z" => {
                match self.tree_set_equals(r, receiver, tree, comparator, other)? {
                    Some(answer) => answer,
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        if (tree.mod_count, tree.clock) != before {
            self.write_tree(receiver, tree, map, &values);
        }
        Ok(match answer {
            Value::Int(flag) if r.descriptor.ends_with(")Z") => boolean(flag != 0),
            answer => Some(answer),
        })
    }

    /// `putAll`/`addAll` as `put`/`add` of each element, up to the first one
    /// that throws; whether a key was new.
    fn tree_put_each(
        &mut self,
        kind: TreeKind,
        tree: &mut RedBlackTree,
        comparator: &Option<Value>,
        values: &mut BTreeMap<String, Value>,
        incoming: &[Value],
    ) -> Result<bool, NativeError> {
        let map = kind.map;
        let mut changed = false;
        for chunk in incoming.chunks(if map { 2 } else { 1 }) {
            let key = &chunk[0];
            let value = chunk.get(1).cloned().unwrap_or(Value::Int(1));
            if kind.concurrent && (*key == NULL || (map && value == NULL)) {
                return Err(thrown("java/lang/NullPointerException"));
            }
            match self.tree_search(tree, comparator, key, Walk::Insert)? {
                Ok(None) => {
                    self.tree_compare(comparator, key, key)?;
                    tree.root = Some(tree.new_node(key.clone(), None));
                    values.insert(collection_item_marker(key), value);
                    changed = true;
                }
                Ok(Some((parent, left))) => {
                    tree.add_entry(key.clone(), parent, left);
                    values.insert(collection_item_marker(key), value);
                    changed = true;
                }
                Err(node) if map => {
                    let stored = tree.node(node).key.clone();
                    tree.value_stored(node);
                    values.insert(collection_item_marker(&stored), value);
                }
                Err(_) => {}
            }
        }
        Ok(changed)
    }

    /// The constructors: an optional comparator, or a source map/collection
    /// (a sorted one of the same kind is copied with `buildFromSorted`).
    fn construct_tree(
        &mut self,
        receiver: &Value,
        kind: TreeKind,
        descriptor: &str,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(marker) = expect_ref(receiver).cloned() else {
            return Ok(None);
        };
        let map = kind.map;
        let owner = kind.class();
        let empty = MethodRef {
            owner: owner.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        // javac's overload decides, not the argument's class: only
        // `(SortedSet)`/`(SortedMap)` take the source's comparator.
        let sorted = matches!(
            descriptor,
            "(Ljava/util/SortedSet;)V" | "(Ljava/util/SortedMap;)V"
        );
        let source = match (descriptor, args) {
            ("()V", []) => None,
            ("(Ljava/util/Comparator;)V", [comparator]) => {
                // A `null` comparator is natural order.
                self.host.invoke_instance(&empty, receiver, &[])?;
                if *comparator != Value::Ref(None) {
                    self.host
                        .set_collection_comparator(&marker, comparator.clone());
                }
                self.host
                    .store_red_black_tree(&marker, RedBlackTree::default());
                return Ok(Some(Value::Void));
            }
            (_, [Value::Ref(None)]) if kind.concurrent => {
                return Err(skip_list::null_source(descriptor));
            }
            (_, [Value::Ref(None)]) => return Err(thrown("java/lang/NullPointerException")),
            (_, [arg]) if self.host_collection_kind(arg).is_some() => Some(arg.clone()),
            _ => return Ok(None),
        };
        self.host.invoke_instance(&empty, receiver, &[])?;
        self.host
            .store_red_black_tree(&marker, RedBlackTree::default());
        let Some(source) = source else {
            return Ok(Some(Value::Void));
        };
        // `TreeMap(SortedMap)`/`TreeSet(SortedSet)` and their skip-list
        // counterparts take the source's comparator; `(Map)`/`(Collection)`
        // start with natural order, whatever the source is.
        let wanted = if map {
            CollectionKind::Map
        } else {
            CollectionKind::Set
        };
        if kind.concurrent && sorted && self.tree_kind(&source).is_none() {
            // A sorted view: its comparator is not known here.
            self.host.unknown_operand_call(&MethodRef {
                descriptor: descriptor.into(),
                ..empty
            })?;
            return Ok(Some(Value::Void));
        }
        let same_sorted_family = sorted
            && self.tree_kind(&source).is_some_and(|src| src.map == map)
            && self.host_collection_kind(&source) == Some(wanted);
        if same_sorted_family
            && let Some(comparator) =
                expect_ref(&source).and_then(|source| self.host.collection_comparator(source))
        {
            self.host.set_collection_comparator(&marker, comparator);
        }
        if kind.concurrent && kind.map && same_sorted_family {
            // `ConcurrentSkipListMap(SortedMap)` builds from the sorted entries
            // without calling the comparator, while still rejecting null keys or values.
            let incoming = self.collection_elements(&source)?;
            if incoming.iter().any(|item| *item == Value::Ref(None)) {
                return Err(thrown("java/lang/NullPointerException"));
            }
            let keys: Vec<Value> = incoming.iter().step_by(2).cloned().collect();
            let mut tree = RedBlackTree::build_from_sorted(&keys);
            tree.levels = match keys.len() {
                0..=3 => Levels::Flat,
                4 => Levels::LastOfFour,
                _ => Levels::Unknown,
            };
            let values: BTreeMap<String, Value> = incoming
                .chunks(2)
                .map(|pair| {
                    (
                        collection_item_marker(&pair[0]),
                        pair.get(1).cloned().unwrap_or(Value::Ref(None)),
                    )
                })
                .collect();
            self.write_tree(receiver, &mut tree, true, &values);
            self.host.store_red_black_tree(&marker, tree);
            return Ok(Some(Value::Void));
        }
        let copy = MethodRef {
            owner: owner.into(),
            name: if map { "putAll" } else { "addAll" }.into(),
            descriptor: if map {
                "(Ljava/util/Map;)V"
            } else {
                "(Ljava/util/Collection;)Z"
            }
            .into(),
        };
        self.invoke_tree_collection(&copy, 0xb6, Some(receiver), std::slice::from_ref(&source))?;
        Ok(Some(Value::Void))
    }
}

/// The members that call back into the jar while the tree is live: the
/// `compute` family, `merge` and `forEach`.
#[derive(Clone, Copy, PartialEq)]
enum TreeCallback {
    ComputeIfAbsent,
    ComputeIfPresent,
    Compute,
    Merge,
    /// `TreeMap.forEach(BiConsumer)`.
    MapForEach,
    /// `TreeSet.forEach(Consumer)`, which is `Iterable.forEach`.
    SetForEach,
    /// `TreeMap.replaceAll(BiFunction)`.
    ReplaceAll,
    /// `TreeSet.removeIf`, which is `Collection.removeIf`.
    SetRemoveIf,
}

impl TreeCallback {
    /// The member `r` names on a tree map (`map`) or set, by exact name and
    /// descriptor.
    fn of(map: bool, r: &MethodRef) -> Option<Self> {
        const FUNCTION: &str =
            "(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object;";
        const BI_FUNCTION: &str =
            "(Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;";
        const MERGE: &str = "(Ljava/lang/Object;Ljava/lang/Object;Ljava/util/function/BiFunction;)Ljava/lang/Object;";
        Some(match (map, r.name.as_str(), r.descriptor.as_str()) {
            (true, "computeIfAbsent", FUNCTION) => Self::ComputeIfAbsent,
            (true, "computeIfPresent", BI_FUNCTION) => Self::ComputeIfPresent,
            (true, "compute", BI_FUNCTION) => Self::Compute,
            (true, "merge", MERGE) => Self::Merge,
            (true, "forEach", "(Ljava/util/function/BiConsumer;)V") => Self::MapForEach,
            (false, "forEach", "(Ljava/util/function/Consumer;)V") => Self::SetForEach,
            (true, "replaceAll", "(Ljava/util/function/BiFunction;)V") => Self::ReplaceAll,
            (false, "removeIf", "(Ljava/util/function/Predicate;)Z") => Self::SetRemoveIf,
            _ => return None,
        })
    }
}

/// The values of a map's flat `k, v` list by key marker; a set has none.
fn tree_values(entries: &[Value], map: bool) -> BTreeMap<String, Value> {
    if !map {
        return BTreeMap::new();
    }
    entries
        .chunks(2)
        .filter_map(|pair| Some((collection_item_marker(&pair[0]), pair.get(1)?.clone())))
        .collect()
}

/// The value the host keeps for `key` in a map's flat `k, v` list.
fn stored_value(entries: &[Value], key: &Value) -> Value {
    let marker = collection_item_marker(key);
    entries
        .chunks(2)
        .find(|pair| pair[0] == *key)
        .or_else(|| {
            entries
                .chunks(2)
                .find(|pair| collection_item_marker(&pair[0]) == marker)
        })
        .and_then(|pair| pair.get(1).cloned())
        .unwrap_or(Value::Ref(None))
}

/// The key a collection is stored under, empty for what is no reference.
fn marker_of(value: &Value) -> &str {
    expect_ref(value).map_or("", |marker| marker.as_str())
}

fn map_equals() -> MethodRef {
    MethodRef {
        owner: "java/util/Map".into(),
        name: "equals".into(),
        descriptor: "(Ljava/lang/Object;)Z".into(),
    }
}

fn concurrent_modification() -> NativeError {
    thrown("java/util/ConcurrentModificationException")
}

impl<H: Host> Runtime<'_, H> {
    /// The tree of `receiver`, reconciled with the host's list, and that
    /// list. On an error the tree is put back first.
    fn load_tree(
        &mut self,
        receiver: &Value,
        marker: &str,
        comparator: &Option<Value>,
        map: bool,
    ) -> Result<(RedBlackTree, Vec<Value>), NativeError> {
        let mut entries = self.collection_elements(receiver)?;
        let mut tree = self.take_tree(marker, &entries, map);
        match self.sync_tree(receiver, marker, &mut tree, comparator, &entries, map) {
            Ok(false) => {}
            Ok(true) => entries = self.collection_elements(receiver)?,
            Err(error) => {
                self.host.store_red_black_tree(marker, tree);
                return Err(error);
            }
        }
        Ok((tree, entries))
    }

    /// Run `function` on `args` with the tree put back (the jar may call
    /// the map), then take it again: `Ok(None)` when the call changed the
    /// map's structure, which the JDK's `modCount` check turns into a
    /// `ConcurrentModificationException`.
    #[allow(clippy::type_complexity)]
    fn tree_callback(
        &mut self,
        receiver: &Value,
        marker: &str,
        comparator: &Option<Value>,
        map: bool,
        tree: RedBlackTree,
        call: impl FnOnce(&mut Self) -> Result<Value, NativeError>,
    ) -> Result<(Value, Option<(RedBlackTree, Vec<Value>)>), NativeError> {
        let expected = tree.mod_count;
        self.host.store_red_black_tree(marker, tree);
        let answer = call(self)?;
        let (tree, entries) = self.load_tree(receiver, marker, comparator, map)?;
        if tree.mod_count != expected || tree.tainted {
            self.host.store_red_black_tree(marker, tree);
            return Ok((answer, None));
        }
        Ok((answer, Some((tree, entries))))
    }

    /// `computeIfAbsent`/`computeIfPresent`/`compute`/`merge` and
    /// `forEach`, as JDK 25's `TreeMap` runs them: the `put` walk (or
    /// `getEntry` for `computeIfPresent`) before the function, the function
    /// checked by `callMappingFunctionWithCheck`/`callRemappingFunction-
    /// WithCheck`, then `addEntry` (`addEntryToEmptyMap`, which compares
    /// the key with itself, for an empty map), `deleteEntry` for a `null`
    /// result, or the value replaced in place. `TreeMap.forEach` throws
    /// right after the action that changed the map; `TreeSet.forEach` is a
    /// loop, which throws at the next step unless the change came at the
    /// last element.
    fn tree_callback_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        kind: TreeKind,
        callback: TreeCallback,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let map = kind.map;
        let null = Value::Ref(None);
        let function = match (callback, args) {
            (TreeCallback::Merge, [_, _, function]) | (_, [_, function]) | (_, [function]) => {
                function.clone()
            }
            _ => return Ok(None),
        };
        if function == null {
            return Err(thrown("java/lang/NullPointerException"));
        }
        if callback == TreeCallback::Merge && args[1] == null {
            return Err(thrown("java/lang/NullPointerException"));
        }
        let comparator = self.host.collection_comparator(marker);
        let (tree, entries) = self.load_tree(receiver, marker, &comparator, map)?;
        if tree.tainted {
            // Keys this tree could not place: counted and tainted without mutating.
            self.host.store_red_black_tree(marker, tree);
            return self.count_and_taint_collection(r, receiver).map(Some);
        }
        if kind.concurrent {
            return self
                .skip_callback(
                    r,
                    receiver,
                    marker,
                    callback,
                    &comparator,
                    tree,
                    args,
                    &function,
                )
                .map(Some);
        }
        match callback {
            TreeCallback::ReplaceAll => self
                .tree_replace_all(r, receiver, marker, &comparator, tree, entries, &function)
                .map(Some),
            TreeCallback::SetRemoveIf => self
                .tree_set_remove_if(r, receiver, marker, &comparator, tree, &function)
                .map(Some),
            TreeCallback::MapForEach | TreeCallback::SetForEach => self
                .tree_for_each(
                    receiver,
                    marker,
                    map,
                    callback,
                    &comparator,
                    tree,
                    &function,
                )
                .map(Some),
            _ => self
                .tree_compute(
                    r,
                    receiver,
                    marker,
                    callback,
                    &comparator,
                    tree,
                    entries,
                    args,
                    &function,
                )
                .map(Some),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tree_compute(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        callback: TreeCallback,
        comparator: &Option<Value>,
        tree: RedBlackTree,
        entries: Vec<Value>,
        args: &[Value],
        function: &Value,
    ) -> Result<Value, NativeError> {
        let null = Value::Ref(None);
        let key = args[0].clone();
        // The walk: `Err(node)` for the key's entry, `Ok(place)` for where a
        // new key goes (`None`: the empty map).
        let searched = if callback == TreeCallback::ComputeIfPresent {
            self.tree_get(&tree, comparator, &key, Walk::Find)
                .map(|found| found.map_or(Ok(None), Err))
        } else {
            self.tree_search(&tree, comparator, &key, Walk::Insert)
        };
        let found = match searched {
            Ok(found) => found,
            Err(error) => {
                self.host.store_red_black_tree(marker, tree);
                return Err(error);
            }
        };
        let old = match found {
            Err(node) => stored_value(&entries, &tree.node(node).key.clone()),
            Ok(_) => null.clone(),
        };
        // The function's arguments, or the answer without calling it.
        let call: Option<Vec<Value>> = match (callback, &found) {
            (TreeCallback::ComputeIfAbsent, Err(_)) if old != null => {
                self.host.store_red_black_tree(marker, tree);
                return Ok(old);
            }
            (TreeCallback::ComputeIfAbsent, _) => Some(vec![key.clone()]),
            (TreeCallback::ComputeIfPresent, Err(_)) if old != null => {
                Some(vec![key.clone(), old.clone()])
            }
            (TreeCallback::ComputeIfPresent, _) => {
                self.host.store_red_black_tree(marker, tree);
                return Ok(null);
            }
            (TreeCallback::Compute, _) => Some(vec![key.clone(), old.clone()]),
            // `merge`: the function only for an entry with a value.
            (_, Err(_)) if old != null => Some(vec![old.clone(), args[1].clone()]),
            _ => None,
        };
        let (value, mut tree, entries) = match call {
            Some(call) => {
                let (iface, desc) = if callback == TreeCallback::ComputeIfAbsent {
                    (
                        "java/util/function/Function",
                        "(Ljava/lang/Object;)Ljava/lang/Object;",
                    )
                } else {
                    (
                        "java/util/function/BiFunction",
                        "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                    )
                };
                let expected = tree.mod_count;
                self.host.store_red_black_tree(marker, tree);
                let value =
                    match self.run_checked_callback(iface, "apply", desc, function, &call)? {
                        crate::runtime::map_compute::CallbackOutcome::Exact(v) => v,
                        crate::runtime::map_compute::CallbackOutcome::Counted => {
                            return self.count_and_taint_collection(r, receiver);
                        }
                    };
                let (tree, entries) = self.load_tree(receiver, marker, comparator, true)?;
                if tree.tainted {
                    self.host.store_red_black_tree(marker, tree);
                    return self.count_and_taint_collection(r, receiver);
                }
                if tree.mod_count != expected {
                    self.host.store_red_black_tree(marker, tree);
                    return Err(concurrent_modification());
                }
                (value, tree, entries)
            }
            None => (args[1].clone(), tree, entries),
        };
        let mut values: BTreeMap<String, Value> = entries
            .chunks(2)
            .map(|pair| (collection_item_marker(&pair[0]), pair[1].clone()))
            .collect();
        match found {
            // `computeIfAbsent` keeps a `null` result on an existing entry.
            Err(node) if value == null && callback != TreeCallback::ComputeIfAbsent => {
                values.remove(&collection_item_marker(&tree.node(node).key.clone()));
                tree.delete_entry(node);
            }
            Err(node) => {
                values.insert(
                    collection_item_marker(&tree.node(node).key.clone()),
                    value.clone(),
                );
            }
            Ok(_) if value == null => {}
            Ok(None) => {
                // `addEntryToEmptyMap`: `compare(key, key)` first.
                if let Err(error) = self.tree_compare(comparator, &key, &key) {
                    self.host.store_red_black_tree(marker, tree);
                    return Err(error);
                }
                tree.root = Some(tree.new_node(key.clone(), None));
                values.insert(collection_item_marker(&key), value.clone());
            }
            Ok(Some((parent, left))) => {
                tree.add_entry(key.clone(), parent, left);
                values.insert(collection_item_marker(&key), value.clone());
            }
        }
        self.write_tree(receiver, &mut tree, true, &values);
        self.host.store_red_black_tree(marker, tree);
        Ok(value)
    }

    #[allow(clippy::too_many_arguments)]
    fn tree_for_each(
        &mut self,
        receiver: &Value,
        marker: &str,
        map: bool,
        callback: TreeCallback,
        comparator: &Option<Value>,
        mut tree: RedBlackTree,
        action: &Value,
    ) -> Result<Value, NativeError> {
        let mut at = tree.first();
        let mut entries = self.collection_elements(receiver)?;
        while let Some(node) = at {
            let key = tree.node(node).key.clone();
            // The iterator's `next` is taken before the action runs.
            let next = tree.successor(node);
            let (target, call): ((&str, &str, &str), Vec<Value>) = if map {
                let value = stored_value(&entries, &key);
                (
                    (
                        "java/util/function/BiConsumer",
                        "accept",
                        "(Ljava/lang/Object;Ljava/lang/Object;)V",
                    ),
                    vec![key, value],
                )
            } else {
                (
                    (
                        "java/util/function/Consumer",
                        "accept",
                        "(Ljava/lang/Object;)V",
                    ),
                    vec![key],
                )
            };
            let action = action.clone();
            let (_, live) =
                self.tree_callback(receiver, marker, comparator, map, tree, |this| {
                    this.run_functional(target, &action, &call)?;
                    Ok(Value::Void)
                })?;
            let Some((live, live_entries)) = live else {
                // `TreeMap.forEach` checks after every action; the loop of
                // `TreeSet.forEach` only on its next step.
                if callback == TreeCallback::MapForEach || next.is_some() {
                    return Err(concurrent_modification());
                }
                return Ok(Value::Void);
            };
            tree = live;
            entries = live_entries;
            at = next;
        }
        self.host.store_red_black_tree(marker, tree);
        Ok(Value::Void)
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Whether `value`'s iteration order is the JDK's: a list, a tree, or a
    /// hash collection whose table order is known.
    fn iteration_order_known(&mut self, value: &Value) -> bool {
        if self.host_collection_kind(value) == Some(CollectionKind::List)
            || self.tree_kind(value).is_some()
        {
            return true;
        }
        let Some(marker) = expect_ref(value) else {
            return false;
        };
        if self.hash_table_kind(value).is_none() {
            return false;
        }
        match self.host.take_hash_table(marker) {
            Some(table) => {
                let known = !table.order_unknown();
                self.host.store_hash_table(marker, table);
                known
            }
            None => false,
        }
    }

    /// Whether a jar `compareTo`/`equals` or a comparator takes part.
    fn tree_bulk_runs_jar(
        &self,
        tree: &RedBlackTree,
        comparator: &Option<Value>,
        others: &[Value],
    ) -> bool {
        comparator.is_some()
            || tree
                .keys()
                .iter()
                .chain(others)
                .any(|value| self.equality_of(value) != object_methods::Equality::Platform)
    }

    /// Whether a bulk call needs the tree: the host's answers skip a jar's
    /// code, and compare keys of two classes, which `compareTo` refuses.
    fn tree_bulk_engaged(
        &self,
        tree: &RedBlackTree,
        comparator: &Option<Value>,
        others: &[Value],
    ) -> bool {
        let class = |value: &Value| match value {
            Value::Boxed(Boxed::Integer(_)) => (std::mem::discriminant(&Value::Int(0)), None),
            Value::Boxed(boxed) => (
                std::mem::discriminant(value),
                Some(std::mem::discriminant(boxed)),
            ),
            _ => (std::mem::discriminant(value), None),
        };
        let own = tree.first().map(|node| class(&tree.node(node).key));
        own.is_some_and(|own| others.iter().any(|other| class(other) != own))
            || self.tree_bulk_runs_jar(tree, comparator, others)
    }

    /// Walk the tree in order, deleting the keys `doomed` picks, as an
    /// iterator's `remove()` does: a node with two children takes its
    /// successor's key, which is then the iterator's `next`.
    fn tree_remove_where(
        &mut self,
        r: &MethodRef,
        tree: &mut RedBlackTree,
        values: &mut BTreeMap<String, Value>,
        comparator: &Option<Value>,
        mut doomed: impl FnMut(&mut Self, &Value) -> Result<Option<bool>, NativeError>,
    ) -> Result<bool, NativeError> {
        let mut modified = false;
        let mut at = tree.first();
        while let Some(node) = at {
            let key = tree.node(node).key.clone();
            let mut next = tree.successor(node);
            match doomed(self, &key)? {
                Some(true) => {
                    if tree.node(node).left.is_some() && tree.node(node).right.is_some() {
                        next = Some(node);
                    }
                    // A skip list's iterator removes by `remove(key)`.
                    self.note_skip_order(tree, comparator, &key)?;
                    values.remove(&collection_item_marker(&key));
                    tree.delete_entry(node);
                    modified = true;
                }
                Some(false) => {}
                None => {
                    // `c.contains` this runtime cannot answer: counted.
                    self.host.unknown_operand_call(r)?;
                    break;
                }
            }
            at = next;
        }
        Ok(modified)
    }

    /// `TreeSet.containsAll` (`AbstractCollection`'s: `contains(e)` for each
    /// of `c`'s elements, in `c`'s order, each a walk of the tree),
    /// `removeAll` (`AbstractSet`'s: `remove(e)` for each of `c`'s elements
    /// when this set is larger, else this set's iterator removing what
    /// `c.contains`) and `retainAll` (the iterator removing what `c` does not
    /// contain). `None` leaves the call to the host.
    fn tree_set_bulk(
        &mut self,
        r: &MethodRef,
        kind: TreeKind,
        tree: &mut RedBlackTree,
        comparator: &Option<Value>,
        values: &mut BTreeMap<String, Value>,
        other: &Value,
    ) -> Result<Option<Value>, NativeError> {
        if *other == Value::Ref(None) {
            if r.name == "containsAll" {
                return Err(crate::runtime::immutable_collections::contains_all_null(None));
            }
            return Err(thrown("java/lang/NullPointerException"));
        }
        if self.host_collection_kind(other).is_none() {
            return Ok(None);
        }
        let others = self.collection_elements(other)?;
        let null_sensitive = kind.concurrent
            && matches!(r.name.as_str(), "containsAll" | "removeAll")
            && others.contains(&Value::Ref(None));
        let size = tree.keys().len();
        let walks_other = r.name == "containsAll"
            || (r.name == "removeAll" && (kind.concurrent || size > others.len()));
        // An argument that finds by its own order is asked, not scanned.
        let asked = !walks_other && self.finds_by_order(other);
        if !null_sensitive && !asked && !self.tree_bulk_engaged(tree, comparator, &others) {
            return Ok(None);
        }
        if walks_other && !self.iteration_order_known(other) {
            return self.host.unknown_operand_call(r).map(|_| None);
        }
        let answer = match r.name.as_str() {
            "containsAll" => {
                let mut all = true;
                for element in &others {
                    if kind.concurrent && *element == Value::Ref(None) {
                        return Err(thrown("java/lang/NullPointerException"));
                    }
                    if self
                        .tree_get(tree, comparator, element, Walk::Get)?
                        .is_none()
                    {
                        all = false;
                        break;
                    }
                }
                all
            }
            "removeAll" if walks_other => {
                let mut modified = false;
                for element in &others {
                    if kind.concurrent && *element == Value::Ref(None) {
                        return Err(thrown("java/lang/NullPointerException"));
                    }
                    if let Some(node) = self.tree_get(tree, comparator, element, Walk::Find)? {
                        let key = tree.node(node).key.clone();
                        values.remove(&collection_item_marker(&key));
                        tree.delete_entry(node);
                        modified = true;
                    }
                }
                modified
            }
            name => {
                let retain = name == "retainAll";
                let other = other.clone();
                self.tree_remove_where(r, tree, values, comparator, |this, key| {
                    Ok(this
                        .hash_aware_contains(&other, key)?
                        .map(|contained| contained != retain))
                })?
            }
        };
        Ok(Some(Value::Int(i32::from(answer))))
    }

    /// `AbstractSet.equals`: the same object; not a set; another size; else
    /// `containsAll(o)`, where a `ClassCastException` or
    /// `NullPointerException` means `false`.
    fn tree_set_equals(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        tree: &mut RedBlackTree,
        comparator: &Option<Value>,
        other: &Value,
    ) -> Result<Option<Value>, NativeError> {
        if other == receiver {
            return Ok(Some(Value::Int(1)));
        }
        match self.host_collection_kind(other) {
            Some(CollectionKind::Set) => {}
            Some(_) => return Ok(Some(Value::Int(0))),
            None => return Ok(None),
        }
        let others = self.collection_elements(other)?;
        if !self.tree_bulk_engaged(tree, comparator, &others) {
            return Ok(None);
        }
        if others.len() != tree.keys().len() {
            return Ok(Some(Value::Int(0)));
        }
        // The order shows only in the calls a jar's code sees.
        if self.tree_bulk_runs_jar(tree, comparator, &others) && !self.iteration_order_known(other)
        {
            return self.host.unknown_operand_call(r).map(|_| None);
        }
        for element in &others {
            match self.tree_get(tree, comparator, element, Walk::Get) {
                Ok(Some(_)) => {}
                Ok(None) => return Ok(Some(Value::Int(0))),
                Err(NativeError::UncaughtException { class, .. })
                    if class == "java/lang/ClassCastException"
                        || class == "java/lang/NullPointerException" =>
                {
                    return Ok(Some(Value::Int(0)));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(Some(Value::Int(1)))
    }

    /// `TreeMap.replaceAll`: `e.value = function.apply(e.key, e.value)` in key
    /// order, and a `ConcurrentModificationException` right after the call
    /// that changed the structure (the value is stored first).
    #[allow(clippy::too_many_arguments)]
    fn tree_replace_all(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        comparator: &Option<Value>,
        mut tree: RedBlackTree,
        mut entries: Vec<Value>,
        function: &Value,
    ) -> Result<Value, NativeError> {
        let set_value = |entries: &mut Vec<Value>, key: &Value, value: Value| {
            let wanted = collection_item_marker(key);
            if let Some(index) = entries
                .chunks(2)
                .position(|pair| collection_item_marker(&pair[0]) == wanted)
            {
                entries[index * 2 + 1] = value;
            }
        };
        let mut at = tree.first();
        while let Some(node) = at {
            let key = tree.node(node).key.clone();
            let value = stored_value(&entries, &key);
            let call = [key.clone(), value];
            let expected = tree.mod_count;
            self.host.store_red_black_tree(marker, tree);
            let replaced = match self.run_checked_callback(
                "java/util/function/BiFunction",
                "apply",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                function,
                &call,
            )? {
                crate::runtime::map_compute::CallbackOutcome::Exact(v) => v,
                crate::runtime::map_compute::CallbackOutcome::Counted => {
                    return self.count_and_taint_collection(r, receiver);
                }
            };
            let (live, live_entries) = self.load_tree(receiver, marker, comparator, true)?;
            if live.tainted {
                self.host.store_red_black_tree(marker, live);
                return self.count_and_taint_collection(r, receiver);
            }
            if live.mod_count != expected {
                self.host.store_red_black_tree(marker, live);
                let mut now = self.collection_elements(receiver)?;
                set_value(&mut now, &key, replaced);
                self.host.replace_mutable_collection(receiver, now);
                return Err(concurrent_modification());
            }
            tree = live;
            entries = live_entries;
            set_value(&mut entries, &key, replaced);
            self.host
                .replace_mutable_collection(receiver, entries.clone());
            at = tree.successor(node);
        }
        self.host.store_red_black_tree(marker, tree);
        Ok(Value::Void)
    }

    /// `Collection.removeIf` on a `TreeSet`: the iterator tests each key in
    /// order and `remove()`s it at once (so a predicate that throws leaves
    /// the earlier removals done); `next()`/`remove()` throw after a change
    /// the predicate made, and a change at the last key ends the loop.
    fn tree_set_remove_if(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        marker: &str,
        comparator: &Option<Value>,
        mut tree: RedBlackTree,
        predicate: &Value,
    ) -> Result<Value, NativeError> {
        let mut removed = false;
        let mut at = tree.first();
        while let Some(node) = at {
            let key = tree.node(node).key.clone();
            let mut next = tree.successor(node);
            let expected = tree.mod_count;
            self.host.store_red_black_tree(marker, tree);
            let holds = match self.run_checked_callback(
                "java/util/function/Predicate",
                "test",
                "(Ljava/lang/Object;)Z",
                predicate,
                std::slice::from_ref(&key),
            )? {
                crate::runtime::map_compute::CallbackOutcome::Exact(answer) => {
                    matches!(answer, Value::Int(flag) if flag != 0)
                }
                crate::runtime::map_compute::CallbackOutcome::Counted => {
                    return self.count_and_taint_collection(r, receiver);
                }
            };
            let (live, _) = self.load_tree(receiver, marker, comparator, false)?;
            if live.tainted {
                self.host.store_red_black_tree(marker, live);
                return self.count_and_taint_collection(r, receiver);
            }
            if live.mod_count != expected {
                self.host.store_red_black_tree(marker, live);
                // `remove()` checks first; else `hasNext` is `next != null`.
                if holds || next.is_some() {
                    return Err(concurrent_modification());
                }
                return Ok(Value::Int(i32::from(removed)));
            }
            tree = live;
            if holds {
                if tree.node(node).left.is_some() && tree.node(node).right.is_some() {
                    next = Some(node);
                }
                tree.delete_entry(node);
                self.write_tree(receiver, &mut tree, false, &BTreeMap::new());
                // The iterator's own `remove()` bumps `modCount` and takes it.
                self.bump_mod_count(marker, false);
                removed = true;
            }
            at = next;
        }
        self.host.store_red_black_tree(marker, tree);
        Ok(Value::Int(i32::from(removed)))
    }
}
