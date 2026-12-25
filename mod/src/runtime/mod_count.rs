//! `modCount`: JDK 25's structural-modification counter, per collection.
//!
//! Java's fail-fast iterators, `forEach`, `removeIf` and the `compute`
//! family compare a collection's `modCount` with the value they started
//! from. A change that undoes itself (`add` then `remove`, `remove` then
//! `put` of the same key) still moved it, and some members move it without
//! changing anything: `ArrayList.addAll` of an empty collection, `sort` of
//! a sorted list, `clear` of an empty one. Comparing contents misses all of
//! these, so this module keeps the counter itself.
//!
//! Every call the interpreter dispatches to a host collection passes
//! through [`Runtime::mod_count_before`] and [`Runtime::mod_count_after`],
//! which bump the receiver's counter by JDK 25's rule for that member
//! ([`mod_rule`]):
//!
//! - **Always**: `clear` everywhere; `ArrayList`/`Vector` `addAll`, `sort`,
//!   `replaceAll` and `trimToSize`; `Vector.removeElement`/`setSize`/
//!   `removeAllElements`/`remove`; `PriorityQueue`'s `removeIf`/`removeAll`/
//!   `retainAll` (`bulkRemove` bumps first).
//! - **When the size changed**: every other member that can insert or
//!   remove (`add`, `remove`, `put` of a new key, `poll`, `compute`...).
//!   For one call, a size change is exactly a structural change: no member
//!   inserts and removes at once, and the ones that change nothing
//!   structural (`set`, `put` of a present key, `LinkedList.sort`, a map's
//!   `replaceAll`) leave the size alone.
//! - **Unknown**: `ensureCapacity` (it bumps only when the backing array
//!   grows, which the host does not model) and the sequenced `putFirst`/
//!   `putLast`/`addFirst`/`addLast` of the linked hash collections (they
//!   bump when they move a present key). These bump an "uncertain" count
//!   next to the counter, and a check that sees it moved is counted, not
//!   answered.
//!
//! The only counts that matter are equal or not, so a call that bumps more
//! than once (`removeAll`) bumps once here.
//!
//! **`subList`** is a view in Java; the host hands out a copy. This module
//! links the copy to its parent ([`SubListLink`]): every call on the copy
//! first checks that the parent's counter is where the view last saw it
//! (`checkForComodification`, a `ConcurrentModificationException` if not)
//! and re-reads its range, and after the call writes the copy back into
//! the parent's range, bumping the parent for a structural change. A
//! sub-list of a sub-list writes through both.

use super::*;

/// A collection's `modCount`, how many of its bumps were guesses, and whether
/// an unmodelled bulk mutation through a sub-list left its contents unknown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModStamp {
    count: u64,
    uncertain: u64,
    contents_unknown: bool,
}

/// How a `modCount` check ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModVerdict {
    /// `modCount == expectedModCount`.
    Same,
    /// A structural change: Java throws `ConcurrentModificationException`.
    Changed,
    /// A member that may or may not have bumped it ran: counted.
    Unknown,
}

impl ModStamp {
    /// The stamp of a collection whose `modCount` the host keeps no count of
    /// (`Host::mod_stamp`'s default): every check against it is unknown and
    /// counted, never a silent "unchanged".
    pub(crate) const UNKEPT: ModStamp = ModStamp {
        count: u64::MAX,
        uncertain: u64::MAX,
        contents_unknown: false,
    };

    /// The check of `expected` against this (live) stamp.
    pub(crate) fn verdict(self, expected: ModStamp) -> ModVerdict {
        if self == Self::UNKEPT || expected == Self::UNKEPT {
            ModVerdict::Unknown
        } else if self == expected {
            ModVerdict::Same
        } else if self.count.saturating_sub(self.uncertain)
            != expected.count.saturating_sub(expected.uncertain)
        {
            // At least one definite bump happened since `expected`: even if an
            // uncertain call also ran, the counter/array definitely moved.
            ModVerdict::Changed
        } else if self.uncertain != expected.uncertain
            || self.contents_unknown != expected.contents_unknown
        {
            ModVerdict::Unknown
        } else {
            ModVerdict::Changed
        }
    }

    pub(crate) fn bumped(self, uncertain: bool) -> Self {
        if self == Self::UNKEPT {
            return self;
        }
        ModStamp {
            count: self.count + 1,
            uncertain: self.uncertain + u64::from(uncertain),
            contents_unknown: self.contents_unknown,
        }
    }

    pub(crate) fn bumped_unknown_contents(self) -> Self {
        if self == Self::UNKEPT {
            return self;
        }
        ModStamp {
            count: self.count + 1,
            uncertain: self.uncertain + 1,
            contents_unknown: true,
        }
    }

    pub(crate) fn encode(self) -> String {
        if self.contents_unknown {
            format!("{},{},1", self.count, self.uncertain)
        } else {
            format!("{},{}", self.count, self.uncertain)
        }
    }

    pub(crate) fn decode(text: &str) -> Option<Self> {
        let mut parts = text.split(',');
        let count = parts.next()?.parse().ok()?;
        let uncertain = parts.next()?.parse().ok()?;
        let contents_unknown = match parts.next() {
            None => false,
            Some("1") => true,
            Some("0") => false,
            Some(_) => return None,
        };
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            count,
            uncertain,
            contents_unknown,
        })
    }
}

/// Where a `subList` copy sits in its parent, and the parent's counter when
/// the view last synchronised with it.
#[derive(Clone, Debug, PartialEq)]
pub struct SubListLink {
    parent: String,
    offset: usize,
    size: usize,
    expected: ModStamp,
}

impl SubListLink {
    /// The link of a `subList` of `parent`, `size` elements from `offset`,
    /// taken at the parent's `expected` counter.
    pub(crate) fn new(parent: &str, offset: usize, size: usize, expected: ModStamp) -> Self {
        Self {
            parent: parent.to_owned(),
            offset,
            size,
            expected,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ModRule {
    /// Bumps on every call.
    Always,
    /// Bumps when the call inserted or removed (the size changed).
    Resized,
    /// May bump; the host cannot tell.
    Uncertain,
}

/// The collections whose `modCount` (or copy-on-write array generation, for
/// `CopyOnWriteArrayList`) is kept. `ArrayDeque` has none, but its iterator
/// reads the live array, so a change under it is noted the same way (and
/// counted there). `CopyOnWriteArrayList` tracks its backing array generation
/// here so `COWSubList` views detect every array replacement (including `set`
/// and writes through sibling/nested views), while [`Runtime::has_mod_count`]
/// still returns `false` because COW iterators and spliterators are snapshot
/// based rather than fail-fast.
fn tracked(class: &str) -> bool {
    matches!(
        class,
        "java/util/ArrayList"
            | "java/util/Vector"
            | "java/util/Stack"
            | "java/util/LinkedList"
            | "java/util/concurrent/CopyOnWriteArrayList"
            | "java/util/ArrayDeque"
            | "java/util/PriorityQueue"
            | "java/util/HashMap"
            | "java/util/LinkedHashMap"
            | "java/util/TreeMap"
            | "java/util/IdentityHashMap"
            | "java/util/WeakHashMap"
            | "java/util/Hashtable"
            | "java/util/HashSet"
            | "java/util/LinkedHashSet"
            | "java/util/TreeSet"
    )
}

/// Members that may change a collection's structure.
fn is_collection_read(r: &MethodRef) -> bool {
    matches!(
        r.name.as_str(),
        "get"
            | "size"
            | "toString"
            | "iterator"
            | "listIterator"
            | "spliterator"
            | "equals"
            | "hashCode"
            | "contains"
            | "indexOf"
            | "lastIndexOf"
            | "isEmpty"
            | "toArray"
    )
}

/// Sub-list members that mutate the view's own row and therefore need to write
/// back into the parent in [`Runtime::mod_count_after`]. Non-mutating members
/// (such as `forEach`, `equals`, `contains`, `iterator`, `stream`, `subList`)
/// must never write the view's copy back into the parent, or a callback inside
/// them that mutated the parent would be clobbered and a stale COW view would
/// be silently resynchronised.
fn is_sub_list_mutator(name: &str) -> bool {
    matches!(
        name,
        "add"
            | "addAll"
            | "addFirst"
            | "addLast"
            | "set"
            | "remove"
            | "removeAll"
            | "retainAll"
            | "removeFirst"
            | "removeLast"
            | "removeIf"
            | "clear"
    )
}

fn may_modify(name: &str) -> bool {
    matches!(
        name,
        "add"
            | "addAll"
            | "addIfAbsent"
            | "addAllAbsent"
            | "addElement"
            | "insertElementAt"
            | "addFirst"
            | "addLast"
            | "offer"
            | "offerFirst"
            | "offerLast"
            | "push"
            | "pop"
            | "poll"
            | "pollFirst"
            | "pollLast"
            | "pollFirstEntry"
            | "pollLastEntry"
            | "remove"
            | "removeAll"
            | "retainAll"
            | "removeIf"
            | "removeFirst"
            | "removeLast"
            | "removeFirstOccurrence"
            | "removeLastOccurrence"
            | "removeElement"
            | "removeElementAt"
            | "removeAllElements"
            | "removeRange"
            | "clear"
            | "put"
            | "putAll"
            | "putIfAbsent"
            | "putFirst"
            | "putLast"
            | "compute"
            | "computeIfAbsent"
            | "computeIfPresent"
            | "merge"
            | "replaceAll"
            | "sort"
            | "trimToSize"
            | "ensureCapacity"
            | "setSize"
    )
}

/// JDK 25's `modCount` (or `CopyOnWriteArrayList` array-replacement) rule for
/// `name` on a collection of `class`.
fn mod_rule(class: &str, name: &str) -> Option<ModRule> {
    if !may_modify(name) {
        return None;
    }
    if class == "java/util/concurrent/CopyOnWriteArrayList" {
        return Some(match name {
            // `CopyOnWriteArrayList.add`/`sort`/`replaceAll` always allocate
            // and install a new backing array. `clear` installs
            // `EMPTY_ELEMENTDATA` (overridden to `Uncertain` in
            // `mod_count_before` when already empty). `addIfAbsent`/
            // `addAllAbsent` are unmodelled (counted). `addAll`/`remove`/
            // `removeAll`/`retainAll`/`removeIf` install a new array iff the
            // size changed.
            "add" | "addFirst" | "addLast" | "sort" | "replaceAll" | "clear" => ModRule::Always,
            "addIfAbsent" | "addAllAbsent" => ModRule::Uncertain,
            _ => ModRule::Resized,
        });
    }
    let array_list = matches!(
        class,
        "java/util/ArrayList" | "java/util/Vector" | "java/util/Stack"
    );
    let vector = matches!(class, "java/util/Vector" | "java/util/Stack");
    let linked_hash = matches!(class, "java/util/LinkedHashMap" | "java/util/LinkedHashSet");
    Some(match name {
        "clear" => ModRule::Always,
        "addAll" | "sort" | "replaceAll" | "trimToSize" if array_list => ModRule::Always,
        "removeElement" | "removeAllElements" | "setSize" if vector => ModRule::Always,
        // `Vector.remove(Object)` is `removeElement` and `remove(int)` counts
        // before it checks the index: both bump the counter for an absent
        // element or an index out of range too (`ArrayList`'s do not). This
        // rule covers a call that returns; the `remove(int)` that throws bumps
        // in `vector_remove_out_of_range`.
        "remove" if vector => ModRule::Always,
        "removeIf" | "removeAll" | "retainAll" if class == "java/util/PriorityQueue" => {
            ModRule::Always
        }
        "ensureCapacity" if array_list => ModRule::Uncertain,
        "putFirst" | "putLast" | "addFirst" | "addLast" if linked_hash => ModRule::Uncertain,
        _ => ModRule::Resized,
    })
}

impl crate::runtime::StdHost {
    /// `Vector.remove(int)` (`Stack` inherits it) out of range: `modCount`
    /// moves, then past the end it throws with `Vector`'s own message. A
    /// negative index fails in the backing array, whose length the message
    /// names and the host does not keep: counted. `None` for an index in
    /// range and for any other receiver, a `subList` view among them, which
    /// checks its own size first.
    pub(crate) fn vector_remove_out_of_range(
        &mut self,
        r: &MethodRef,
        marker: &str,
        index: i32,
    ) -> Option<Result<Value, NativeError>> {
        let size = self.mutable_collections.get(marker).map_or(0, Vec::len);
        // The capacity row says which rows are a `Vector` (or a jar subclass).
        if usize::try_from(index).is_ok_and(|index| index < size)
            || !matches!(self.mutable_collections.capacity(marker), Some((_, true)))
            || self.sub_list_link(marker).is_some()
        {
            return None;
        }
        let stamp = self.mod_stamp(marker).bumped(false);
        self.store_mod_stamp(marker, stamp);
        Some(if index < 0 {
            self.unknown_operand_call(r)
        } else {
            Err(NativeError::UncaughtException {
                class: "java/lang/ArrayIndexOutOfBoundsException".into(),
                message: Some(format!("Array index out of range: {index}")),
                frame: None,
            })
        })
    }
}

/// The rule for a call on a `subList` view: the root's `removeRange`
/// (`clear`) always bumps an `ArrayList`/`Vector`/`CopyOnWriteArrayList`;
/// everything else reaches the root as an insert or a remove, or not at all
/// (`set`, and `sort`/`replaceAll`, which a sub-list runs through `set` — for
/// `CopyOnWriteArrayList`, `set` is handled separately via `cow_set_rule`
/// because replacing an element clones the array).
fn sub_list_rule(root_class: &str, name: &str) -> Option<ModRule> {
    if !may_modify(name) {
        return None;
    }
    if root_class == "java/util/concurrent/CopyOnWriteArrayList" {
        return Some(match name {
            // `COWSubList.clear` calls `CopyOnWriteArrayList.removeRange`,
            // which always allocates a fresh array even when `size == 0`.
            // `sort` and `replaceAll` on sub-lists are counted via
            // `invoke_sub_list_bulk_mutation` (which marks them unknown).
            "clear" | "add" | "addFirst" | "addLast" => ModRule::Always,
            _ => ModRule::Resized,
        });
    }
    let array_list = matches!(
        root_class,
        "java/util/ArrayList" | "java/util/Vector" | "java/util/Stack"
    );
    Some(if name == "clear" && array_list {
        ModRule::Always
    } else {
        ModRule::Resized
    })
}

/// A call in flight on a tracked collection.
pub(crate) struct ModToken {
    marker: String,
    name: String,
    rule: Option<ModRule>,
    size: usize,
    stamp: ModStamp,
    /// `subList(from, to)`: the view to link once the host made it.
    creates: Option<(usize, usize)>,
    /// An `ArrayDeque`'s layout to follow (`array_deque.rs`).
    deque: DequeStep,
    pub(crate) answer: Option<Value>,
    /// A stale `ArrayList.SubList` member that checks `modCount` after its
    /// work (`equals`, `hashCode`, `indexOf`...): throw once it returned.
    throw_after: bool,
}

/// What a call does to an `ArrayDeque`'s layout.
enum DequeStep {
    None,
    /// A constructor: the layout it gives (`None`: unknown).
    Init(Option<array_deque::DequeLayout>),
    /// A call on a deque: its elements before, and the `Object` argument.
    Call {
        before: Vec<Value>,
        needle: Option<Value>,
    },
}

/// Where a `SubList` member calls `checkForComodification`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SubCheck {
    /// Before its work: a stale view throws.
    Before,
    /// After its work over the root's range (`ArrayList.SubList`'s
    /// `equals`/`hashCode`/`indexOf`/`lastIndexOf`/`contains`).
    After,
    /// Not at all (`subList`, an argument check that fails or returns
    /// first, `equals(this)`), or not against this view
    /// (`ArrayList.SubList.replaceAll` works on the root's range).
    Never,
    /// Its answer over a stale view is not modelled: counted.
    CountIfStale,
}

/// How a call on a `subList` copy goes ahead.
pub(crate) enum SubSync {
    Ready,
    Counted(Value),
    ThrowAfter,
}

/// Three-way classification of how a host/JDK call uses a linked sub-list
/// (or wrapped view / unknown-contents root) passed at a given argument index.
///
/// The default for any unlisted collection-interface parameter is [`Count`],
/// never [`Skip`], so omitting a JDK/library member from the reader list can
/// never silently read a stale sub-list copy:
///
/// 1. [`Read`]: verified against JDK 25 bytecode to read the argument (iterate,
///    copy, size, compare, stringify, hash). Sync/check the view before the
///    call (throwing `ConcurrentModificationException` if stale, re-slicing if
///    current, or counting if uncertain).
/// 2. [`Skip`]: verified against JDK 25 bytecode NOT to read the argument
///    (`Objects.requireNonNull*`, `Collections.unmodifiable*`/`synchronized*`/
///    `checked*`, `Optional.of*`, `Spliterators.spliterator`, empty/unmodifiable
///    bulk ops that throw or return before touching the argument, `Set`/`Map`
///    `equals` of a list), or checked with exact short-circuiting inside
///    `object_methods.rs`/`list_equality.rs` (`Objects.equals`, `Objects.hash`).
/// 3. [`Count`]: default for any other host call whose declared parameter type
///    is a collection interface (`Collection`, `List`, `Iterable`,
///    `SequencedCollection`, `Set`, `Queue`, `Deque`, etc.). Count the call
///    with `unknown_operand_call` rather than guessing either way. Unlisted
///    `Object`-typed parameters still [`Skip`], as they are overwhelmingly
///    element stores (`add`/`put`/`set`/`offer`) and known `Object` readers
///    are listed under [`Read`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArgCollectionUse {
    Read,
    Skip,
    Count,
}

fn is_collection_param_descriptor(param: &str) -> bool {
    matches!(
        param,
        "Ljava/lang/Iterable;"
            | "Ljava/util/Collection;"
            | "Ljava/util/SequencedCollection;"
            | "Ljava/util/List;"
            | "Ljava/util/Set;"
            | "Ljava/util/SequencedSet;"
            | "Ljava/util/SortedSet;"
            | "Ljava/util/NavigableSet;"
            | "Ljava/util/Queue;"
            | "Ljava/util/Deque;"
            | "Ljava/util/concurrent/BlockingQueue;"
            | "Ljava/util/concurrent/BlockingDeque;"
            | "Ljava/util/concurrent/TransferQueue;"
    )
}

impl<H: Host> Runtime<'_, H> {
    /// The live `modCount` of a collection.
    pub(crate) fn mod_stamp(&self, marker: &str) -> ModStamp {
        self.host.mod_stamp(marker)
    }

    /// Bump a collection's `modCount` (`uncertain`: it may not have moved).
    pub(crate) fn bump_mod_count(&mut self, marker: &str, uncertain: bool) {
        let stamp = self.host.mod_stamp(marker).bumped(uncertain);
        self.host.store_mod_stamp(marker, stamp);
    }

    pub(crate) fn mark_sub_list_unknown(&mut self, marker: &str) {
        let stamp = self.host.mod_stamp(marker).bumped_unknown_contents();
        self.host.store_mod_stamp(marker, stamp);
        let root = self.mod_count_root(marker);
        if root != marker {
            let root_stamp = self.host.mod_stamp(&root).bumped_unknown_contents();
            self.host.store_mod_stamp(&root, root_stamp);
        }
    }

    /// The collection whose `modCount` a view's iterator checks: the root
    /// of a chain of sub-lists, the map of a `keySet()`/`values()` copy, the
    /// list under an unmodifiable or synchronized view.
    pub(crate) fn mod_count_root(&self, marker: &str) -> String {
        let mut at = marker.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let next = self
                .host
                .sub_list_link(&at)
                .map(|link| link.parent)
                .or_else(|| self.host.view_copy_source(&at))
                .or_else(|| self.host.unmodifiable_view_source(&at))
                .or_else(|| {
                    self.host
                        .synchronized_wrapped(&crate::runtime::jar_object::stored_value(&at))
                        .and_then(|wrapped| expect_ref(&wrapped).cloned())
                });
            match next {
                Some(next) if next != at => at = next,
                _ => break,
            }
        }
        at
    }

    /// The collection a read of `value` reads: under any chain of
    /// synchronized and unmodifiable wrappers and of reversed views, so a
    /// reversed view of a `subList` is checked and re-read as that list is.
    pub(crate) fn read_source_marker(&self, value: &Value) -> Option<String> {
        let mut marker = self.unwrap_collection_view_marker(value)?;
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(base) = self.host.reversed_view_source(&marker) else {
                break;
            };
            marker = self.unwrap_collection_view_marker(&crate::runtime::jar_object::stored_value(&base))?;
        }
        Some(marker)
    }

    /// Peel any chain of `Collections.synchronized*` and
    /// `Collections.unmodifiable*` wrappers to the underlying collection marker.
    pub(crate) fn unwrap_collection_view_marker(&self, value: &Value) -> Option<String> {
        let mut current = value.clone();
        for _ in 0..MAX_SUPERCLASS_WALK {
            if let Some(wrapped) = self.host.synchronized_wrapped(&current)
                && wrapped != current
            {
                current = wrapped;
                continue;
            }
            if let Some(marker) = expect_ref(&current)
                && let Some(source) = self.host.unmodifiable_view_source(marker)
                && source != *marker
            {
                current = crate::runtime::jar_object::stored_value(&source);
                continue;
            }
            break;
        }
        expect_ref(&current).cloned()
    }

    /// Whether the interpreter will dispatch this call to jar bytecode rather
    /// than a host/JDK model. Jar bodies run their own host calls, so pre-call
    /// argument comodification checks must never run for them.
    fn will_run_jar_body(&self, r: &MethodRef, op: u8, receiver: Option<&Value>) -> bool {
        matches!(
            self.jvm_selection(r, op, receiver),
            Ok(crate::runtime::jvm_dispatch::JvmSelection::Body(_))
        ) || matches!(self.dispatch_owner(r, op, receiver), Some((_, true)))
    }

    /// Whether `collection` is a `CopyOnWriteArrayList` or a `COWSubList` view
    /// over one (including through `Collections.synchronizedList`).
    pub(crate) fn is_copy_on_write_list(&self, collection: &Value) -> bool {
        let Some(marker) = expect_ref(collection) else {
            return false;
        };
        let root = self.mod_count_root(marker);
        let root_value = crate::runtime::jar_object::stored_value(&root);
        self.host_collection_class(&root_value).as_deref()
            == Some("java/util/concurrent/CopyOnWriteArrayList")
    }

    /// Whether `CopyOnWriteArrayList.set(index, element)` clones its backing
    /// array: JDK 25 clones iff `oldValue != element` (reference identity).
    fn cow_set_rule(&self, target: &Value, args: &[Value]) -> Option<ModRule> {
        let [Value::Int(index), new_val] = args else {
            return Some(ModRule::Uncertain);
        };
        let Ok(index) = usize::try_from(*index) else {
            return None;
        };
        let elements = self.collection_elements(target).ok()?;
        let old_val = elements.get(index)?;
        if old_val != new_val {
            Some(ModRule::Always)
        } else if matches!(old_val, Value::Ref(None)) || crate::runtime::jar_object::is_object(old_val) {
            None
        } else {
            // Plain strings and boxed primitives do not preserve Java
            // reference identity here, so a same-value `set` may or may not
            // clone the backing array.
            Some(ModRule::Uncertain)
        }
    }

    fn element_count(&self, value: &Value) -> usize {
        self.host.collection_len(value).unwrap_or(0)
    }

    /// Before a call: whether it may move a tracked collection's `modCount`
    /// (or is a call on a `subList` copy, which is checked and refreshed
    /// first). `Collections.sort`/`addAll` act on their first argument.
    pub(crate) fn mod_count_before(
        &mut self,
        r: &MethodRef,
        op: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<ModToken>, NativeError> {
        // A sub-list read as an argument (copied, compared, printed) checks
        // its list first, as its `toArray`/`iterator`/`toString` would.
        if let Some((marker, answer)) = self.sync_sub_list_arguments(r, op, receiver, args)? {
            return Ok(Some(self.counted_read_token(r, &marker, answer)));
        }
        if let Some(token) = self.reversed_view_call(r, op, receiver, args)? {
            return Ok(Some(token));
        }
        // An unmodifiable wrapper over a sub-list delegates reads (but NOT
        // mutators, `getClass()`, reflexive `equals(this)`, or `subList`,
        // which delegates through `call_virtual`) to the wrapped sub-list's
        // own check point.
        if op != 0xb8
            && r.name != "<init>"
            && r.name != "getClass"
            && r.name != "subList"
            && !crate::runtime::java_immutable::is_mutator(&r.name)
            && let Some(recv) = receiver
            && let Some(recv_marker) = expect_ref(recv)
            && self.host.unmodifiable_view_source(recv_marker).is_some()
            && !(r.name == "equals" && args.first() == Some(recv))
            && let Some(source) = self.read_source_marker(recv)
            && self.host.sub_list_link(&source).is_some()
        {
            let source_value = crate::runtime::jar_object::stored_value(&source);
            let point = self.sub_list_check_point(r, &source, &source_value, args)?;
            match self.sync_sub_list(r, &source, point)? {
                SubSync::Ready => {}
                SubSync::Counted(answer) => {
                    return Ok(Some(self.counted_read_token(r, &source, answer)));
                }
                SubSync::ThrowAfter => {
                    return Ok(Some(ModToken {
                        marker: source,
                        name: r.name.clone(),
                        rule: None,
                        size: 0,
                        stamp: self.host.mod_stamp(recv_marker),
                        creates: None,
                        deque: DequeStep::None,
                        answer: None,
                        throw_after: true,
                    }));
                }
            }
        }
        if op == 0xb7
            && r.owner == "java/util/ArrayDeque"
            && r.name == "<init>"
            && matches!(
                r.descriptor.as_str(),
                "()V" | "(I)V" | "(Ljava/util/Collection;)V"
            )
        {
            let Some(marker) = receiver.and_then(expect_ref).cloned() else {
                return Ok(None);
            };
            let layout = self.deque_constructed(args);
            if let Some(layout) = layout
                && layout.capacity_of() > crate::runtime::MAX_ARRAY_ELEMENTS
            {
                return Err(crate::runtime::array_bound_error(layout.capacity_of() as u128));
            }
            return Ok(Some(ModToken {
                marker,
                name: r.name.clone(),
                rule: None,
                size: 0,
                stamp: ModStamp::default(),
                creates: None,
                deque: DequeStep::Init(layout),
                answer: None,
                throw_after: false,
            }));
        }
        let (target, name) = match op {
            0xb8 if r.owner == "java/util/Collections" => match (r.name.as_str(), args.first()) {
                ("sort", Some(target)) => (target, "sort"),
                ("addAll", Some(target))
                    if args.get(1).is_none_or(|elements| {
                        self.owned_array(elements).is_none_or(|a| !a.is_empty())
                    }) =>
                {
                    (target, "addAll")
                }
                _ => return Ok(None),
            },
            0xb6 | 0xb7 | 0xb9 if r.name != "<init>" => match receiver {
                Some(receiver) => (receiver, r.name.as_str()),
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        let Some(marker) = expect_ref(target) else {
            return Ok(None);
        };
        let creates = name == "subList" && r.descriptor == "(II)Ljava/util/List;";
        let sub_list = self.host.sub_list_link(marker).is_some();
        // A list with views: even a `set` must reach them; a
        // `CopyOnWriteArrayList` also tracks `set` so `removeIf` predicates
        // that call `set` on the list throw `ConcurrentModificationException`.
        let has_views = !self.host.sub_lists_of(marker).is_empty()
            || !self.host.view_copies_of(marker).is_empty();
        if !sub_list && !creates && !has_views && !may_modify(name) && name != "set" {
            return Ok(None);
        }
        let Some(class) = self
            .host_collection_class(target)
            .filter(|class| tracked(class))
        else {
            return Ok(None);
        };
        let root = self.mod_count_root(marker);
        let root_class = if root == *marker {
            class.clone()
        } else {
            self.host_collection_class(&crate::runtime::jar_object::stored_value(&root))
                .unwrap_or_default()
        };
        let is_cow = root_class == "java/util/concurrent/CopyOnWriteArrayList";
        if !sub_list && !creates && !has_views && !may_modify(name) && !is_cow {
            return Ok(None);
        }
        let root_is_uncertain = root == *marker
            && !self.host.sub_lists_of(marker).is_empty()
            && self.host.mod_stamp(&root).contents_unknown;
        if !sub_list && root_is_uncertain && is_collection_read(r) {
            let answer = self.host.unknown_operand_call(r)?;
            return Ok(Some(self.counted_read_token(r, marker, answer)));
        }
        let mut throw_after = false;
        if sub_list {
            let point = self.sub_list_check_point(r, marker, target, args)?;
            match self.sync_sub_list(r, marker, point)? {
                SubSync::Ready => {}
                SubSync::Counted(answer) => {
                    return Ok(Some(self.counted_read_token(r, marker, answer)));
                }
                SubSync::ThrowAfter => throw_after = true,
            }
        }
        let size_before = self.element_count(target);
        let rule = if is_cow && name == "set" {
            self.cow_set_rule(target, args)
        } else if sub_list {
            sub_list_rule(&root_class, name)
        } else if is_cow && name == "clear" && size_before == 0 {
            // `CopyOnWriteArrayList.clear()` installs `EMPTY_ELEMENTDATA`; when
            // already empty the old array may or may not have been that exact
            // singleton (`new CopyOnWriteArrayList()` vs `removeRange(0, 0)`).
            Some(ModRule::Uncertain)
        } else if op == 0xb8 && name == "addAll" {
            // `Collections.addAll`: one `c.add` per element.
            Some(ModRule::Resized)
        } else {
            mod_rule(&class, name)
        };
        let creates = match (creates, args) {
            (true, [Value::Int(from), Value::Int(to)]) if 0 <= *from && from <= to => {
                Some((*from as usize, *to as usize))
            }
            _ => None,
        };
        let deque = if class == "java/util/ArrayDeque"
            && may_modify(name)
            && self.host.deque_layout(marker).is_some()
        {
            DequeStep::Call {
                before: self.collection_elements(target)?,
                needle: match args {
                    [needle] if r.descriptor == "(Ljava/lang/Object;)Z" => Some(needle.clone()),
                    _ => None,
                },
            }
        } else {
            DequeStep::None
        };
        // A map's live entries follow the call (`host_map_entry.rs`).
        self.host.entries_before_call(marker, name, args);
        Ok(Some(ModToken {
            marker: marker.clone(),
            name: name.to_owned(),
            rule,
            size: self.element_count(target),
            stamp: self.host.mod_stamp(marker),
            creates,
            deque,
            answer: None,
            throw_after,
        }))
    }

    /// A call on a reversed view itself (`sequenced.rs`): a read of a
    /// reversed `subList` checks and re-reads that list first, as its
    /// `size`/`iterator` would. A write maps onto the list only for
    /// `add(e)`, `addFirst`, `addLast`, `removeFirst`, `removeLast` and
    /// `clear` of a view of a whole list, whose `modCount` then moves; any
    /// other write is counted, never made to a copy no one reads.
    fn reversed_view_call(
        &mut self,
        r: &MethodRef,
        op: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<ModToken>, NativeError> {
        if op == 0xb8 {
            return self.reversed_argument_write(r, args);
        }
        if !matches!(op, 0xb6 | 0xb7 | 0xb9) || r.name == "getClass" {
            return Ok(None);
        }
        let Some(marker) = receiver.and_then(expect_ref) else {
            return Ok(None);
        };
        let Some(base) = self.host.reversed_view_source(marker) else {
            return Ok(None);
        };
        // `reversed()` answers the list itself, and `equals(this)` is `true`
        // before anything is read.
        if r.name == "reversed" || (r.name == "equals" && args.first() == receiver) {
            return Ok(None);
        }
        let Some(source) = self.read_source_marker(&Value::Ref(Some(marker.clone()))) else {
            return Ok(None);
        };
        let is_copy =
            self.host.sub_list_link(&source).is_some() || self.host.is_detached_sub_list(&source);
        if !crate::runtime::java_immutable::is_mutator(&r.name) && !may_modify(&r.name) {
            if self.host.sub_list_link(&source).is_none() {
                return Ok(None);
            }
            return match self.sync_sub_list(r, &source, SubCheck::Before)? {
                SubSync::Counted(answer) => Ok(Some(self.counted_read_token(r, marker, answer))),
                SubSync::Ready | SubSync::ThrowAfter => Ok(None),
            };
        }
        let list_owner =
            crate::runtime::is_list_owner(&r.owner) || r.owner == "java/util/SequencedCollection";
        if !self.host.reversed_view_modifiable(marker) {
            // Every write is refused (`sequenced.rs`); `removeIf` with no
            // match, and a call through another interface, are counted.
            if list_owner && r.name != "removeIf" {
                return Ok(None);
            }
        } else if !is_copy && list_owner && r.name != "removeIf" {
            let writes_base = matches!(
                (r.name.as_str(), r.descriptor.as_str()),
                ("add", "(Ljava/lang/Object;)Z")
                    | ("addFirst" | "addLast", "(Ljava/lang/Object;)V")
                    | ("removeFirst" | "removeLast", "()Ljava/lang/Object;")
                    | ("clear", "()V")
            );
            let tracked_base = self
                .host_collection_class(&crate::runtime::jar_object::stored_value(&base))
                .is_some_and(|class| tracked(&class));
            if !writes_base || !tracked_base {
                return Ok(None);
            }
            return Ok(Some(ModToken {
                marker: base.clone(),
                name: r.name.clone(),
                rule: Some(ModRule::Resized),
                size: self.element_count(&crate::runtime::jar_object::stored_value(&base)),
                stamp: self.host.mod_stamp(&base),
                creates: None,
                deque: DequeStep::None,
                answer: None,
                throw_after: false,
            }));
        }
        let answer = self.host.unknown_operand_call(r)?;
        Ok(Some(self.counted_read_token(r, marker, answer)))
    }

    /// A `Collections` member that writes the list it is given, on a reversed
    /// view: of a `subList`'s view every one is counted, and `reverse` of any
    /// (its swaps go through a `listIterator` the view has no writes for).
    fn reversed_argument_write(
        &mut self,
        r: &MethodRef,
        args: &[Value],
    ) -> Result<Option<ModToken>, NativeError> {
        if r.owner != "java/util/Collections"
            || !matches!(
                r.name.as_str(),
                "sort" | "reverse" | "shuffle" | "swap" | "fill" | "rotate" | "addAll" | "copy"
            )
        {
            return Ok(None);
        }
        let Some(marker) = args.first().and_then(expect_ref) else {
            return Ok(None);
        };
        if self.host.reversed_view_source(marker).is_none() {
            return Ok(None);
        }
        let of_copy = self
            .read_source_marker(&Value::Ref(Some(marker.clone())))
            .is_some_and(|source| {
                self.host.sub_list_link(&source).is_some()
                    || self.host.is_detached_sub_list(&source)
            });
        if !of_copy && r.name != "reverse" {
            return Ok(None);
        }
        let answer = self.host.unknown_operand_call(r)?;
        Ok(Some(self.counted_read_token(r, marker, answer)))
    }

    fn counted_read_token(&self, r: &MethodRef, marker: &str, answer: Value) -> ModToken {
        ModToken {
            marker: marker.to_owned(),
            name: r.name.clone(),
            rule: None,
            size: 0,
            stamp: self.host.mod_stamp(marker),
            creates: None,
            deque: DequeStep::None,
            answer: Some(answer),
            throw_after: false,
        }
    }

    /// After a call that returned: bump by the member's rule, write a
    /// `subList` copy back into its parent, link a new `subList`, and
    /// re-read the views of a list whose elements a `set` changed.
    pub(crate) fn mod_count_after(
        &mut self,
        token: ModToken,
        value: &Value,
    ) -> Result<(), NativeError> {
        match &token.deque {
            DequeStep::Init(layout) => {
                self.host.store_deque_layout(&token.marker, *layout);
                return Ok(());
            }
            DequeStep::Call { before, needle } => {
                self.deque_stepped(&token.marker, &token.name, needle.as_ref(), before);
            }
            DequeStep::None => {}
        }
        let target = crate::runtime::jar_object::stored_value(&token.marker);
        let size = self.element_count(&target);
        match token.rule {
            Some(ModRule::Always) => self.bump_mod_count(&token.marker, false),
            Some(ModRule::Resized) if size != token.size => {
                self.bump_mod_count(&token.marker, false)
            }
            Some(ModRule::Uncertain) => self.bump_mod_count(&token.marker, true),
            _ => {}
        }
        let after = self.host.mod_stamp(&token.marker);
        self.host.entries_after_call(&token.marker);
        let counted_sub_list_write = self.host.sub_list_link(&token.marker).is_some()
            && matches!(token.name.as_str(), "replaceAll" | "sort");
        let sub_list_mutated = !counted_sub_list_write
            && self.host.sub_list_link(&token.marker).is_some()
            && (token.name == "set" || (is_sub_list_mutator(&token.name) && after != token.stamp));
        if sub_list_mutated {
            let structural =
                (after != token.stamp).then_some(after.uncertain != token.stamp.uncertain);
            // If a callback invoked during this mutator structurally modified
            // the parent without updating this view's link, refuse to clobber
            // the parent and resync the link: count instead of guessing.
            let parent_drifted = token.name != "removeIf"
                && self
                    .host
                    .sub_list_link(&token.marker)
                    .is_some_and(|link| self.host.mod_stamp(link.parent()) != link.expected);
            if parent_drifted {
                self.mark_sub_list_unknown(&token.marker);
                let counted = MethodRef {
                    owner: "java/util/List".into(),
                    name: token.name.clone(),
                    descriptor: "()V".into(),
                };
                self.host.unknown_operand_call(&counted)?;
            } else {
                self.write_back_sub_list(&token.marker, structural);
            }
        }
        if let (Some((from, to)), Some(view)) = (token.creates, expect_ref(value))
            && self.host.holds_collection(value)
        {
            // A nested `COWSubList` points directly at the root
            // `CopyOnWriteArrayList` with cumulative offset `parent.offset + from`
            // and the root's `expectedArray` stamp, NOT at its immediate outer
            // view. That way a write through the nested view replaces the root's
            // array and updates only the nested view's stamp, leaving the outer
            // view stale so its next access throws `ConcurrentModificationException`.
            let link = if self.is_copy_on_write_list(&target)
                && let Some(parent_link) = self.host.sub_list_link(&token.marker)
            {
                SubListLink {
                    parent: parent_link.parent.clone(),
                    offset: parent_link.offset + from,
                    size: to - from,
                    expected: self.host.mod_stamp(&parent_link.parent),
                }
            } else {
                SubListLink {
                    parent: token.marker.clone(),
                    offset: from,
                    size: to - from,
                    expected: after,
                }
            };
            self.host.store_sub_list_link(view, Some(link));
        }
        if !counted_sub_list_write && (is_sub_list_mutator(&token.name) || may_modify(&token.name))
        {
            self.refresh_sub_lists_of(&token.marker);
        }
        // `keySet()`/`values()`/`entrySet()` kept from this map follow it
        // (`hash_collections.rs`).
        self.refresh_map_views(&token.marker);
        if token.throw_after {
            return Err(NativeError::UncaughtException {
                class: "java/util/ConcurrentModificationException".into(),
                message: None,
                frame: None,
            });
        }
        Ok(())
    }

    /// Where a `SubList` member checks `modCount`, by JDK 25's
    /// `ArrayList.SubList` (an `ArrayList` root), `CopyOnWriteArrayList.COWSubList`
    /// (a `CopyOnWriteArrayList` root), or `AbstractList.SubList` (a
    /// `LinkedList`'s or `Vector`'s): the index and argument checks that throw
    /// or return before it, the members that check after their work, and the
    /// ones that never do.
    pub(crate) fn sub_list_check_point(
        &self,
        r: &MethodRef,
        marker: &str,
        target: &Value,
        args: &[Value],
    ) -> Result<SubCheck, NativeError> {
        let root = self.mod_count_root(marker);
        let root_class = self.host_collection_class(&crate::runtime::jar_object::stored_value(&root));
        let array_list = root_class.as_deref() == Some("java/util/ArrayList");
        let cow = root_class.as_deref() == Some("java/util/concurrent/CopyOnWriteArrayList");
        let size = self.element_count(target) as i64;
        let empty = |value: &Value| {
            self.host_collection_kind(value).is_some() && self.element_count(value) == 0
        };
        let outside = |index: &i32, limit: i64| i64::from(*index) < 0 || i64::from(*index) >= limit;
        if cow {
            // Verified against JDK 25 `CopyOnWriteArrayList$COWSubList` bytecode:
            // - `getClass` is final on `Object` and never checks comodification;
            // - `equals`: `o == this` and `!(o instanceof List)` return before
            //   `getArrayChecked()`;
            // - `get(int)` / `set(int, E)` / `remove(int)` call `rangeCheck(index)`
            //   before `checkForComodification()`;
            // - `addAll(int, Collection)` calls `rangeCheckForAdd(index)` before
            //   `getArrayChecked()` (even for an empty collection);
            // - `getFirst`/`getLast`/`removeFirst`/`removeLast` throw
            //   `NoSuchElementException` when `size == 0` before calling `get`/`remove`;
            // - `forEach`/`removeIf`/`removeAll`/`retainAll` check `requireNonNull`
            //   first;
            // - `subList`, `add(int, E)`, `addAll(Collection)`, `containsAll`,
            //   `indexOf`, `lastIndexOf`, `contains`, `hashCode`, `iterator`,
            //   `listIterator`, `spliterator`, `size`, `toArray`, `toString`,
            //   and `clear` all check comodification up front.
            return Ok(match (r.name.as_str(), r.descriptor.as_str(), args) {
                ("getClass", "()Ljava/lang/Class;", []) => SubCheck::Never,
                ("equals", "(Ljava/lang/Object;)Z", [other])
                    if other == target
                        || *other == Value::Ref(None)
                        || self.known_instance_of(other, "java/util/List") == Some(false) =>
                {
                    SubCheck::Never
                }
                ("get" | "remove", "(I)Ljava/lang/Object;", [Value::Int(index)])
                | ("set", "(ILjava/lang/Object;)Ljava/lang/Object;", [Value::Int(index), _])
                    if outside(index, size) =>
                {
                    SubCheck::Never
                }
                ("addAll", "(ILjava/util/Collection;)Z", [Value::Int(index), _])
                    if outside(index, size + 1) =>
                {
                    SubCheck::Never
                }
                (
                    "getFirst" | "getLast" | "removeFirst" | "removeLast",
                    "()Ljava/lang/Object;",
                    [],
                ) if size == 0 => SubCheck::Never,
                ("forEach" | "removeIf" | "removeAll" | "retainAll", _, [Value::Ref(None)]) => {
                    SubCheck::Never
                }
                _ => SubCheck::Before,
            });
        }
        Ok(match (r.name.as_str(), r.descriptor.as_str(), args) {
            ("getClass", "()Ljava/lang/Class;", []) => SubCheck::Never,
            ("subList", _, _) => SubCheck::Never,
            ("equals", "(Ljava/lang/Object;)Z", [other])
                if other == target
                    || *other == Value::Ref(None)
                    || self.known_instance_of(other, "java/util/List") == Some(false) =>
            {
                SubCheck::Never
            }
            ("get" | "remove", "(I)Ljava/lang/Object;", [Value::Int(index)])
            | ("set", "(ILjava/lang/Object;)Ljava/lang/Object;", [Value::Int(index), _])
                if outside(index, size) =>
            {
                SubCheck::Never
            }
            ("add", "(ILjava/lang/Object;)V", [Value::Int(index), _])
                if outside(index, size + 1) =>
            {
                SubCheck::Never
            }
            ("addAll", "(Ljava/util/Collection;)Z", [other]) if empty(other) => SubCheck::Never,
            ("addAll", "(ILjava/util/Collection;)Z", [Value::Int(index), other])
                if outside(index, size + 1) || empty(other) =>
            {
                SubCheck::Never
            }
            ("containsAll", _, [other]) if empty(other) => SubCheck::Never,
            ("containsAll", _, _) if array_list => SubCheck::CountIfStale,
            ("equals" | "hashCode" | "indexOf" | "lastIndexOf" | "contains", _, _)
                if array_list =>
            {
                SubCheck::After
            }
            ("replaceAll", _, _) if array_list => SubCheck::CountIfStale,
            _ => SubCheck::Before,
        })
    }

    /// `checkForComodification` for a call on a `subList` copy, up its chain
    /// of parents, where the member checks it; then its range re-read from
    /// the parent.
    pub(crate) fn sync_sub_list(
        &mut self,
        r: &MethodRef,
        marker: &str,
        point: SubCheck,
    ) -> Result<SubSync, NativeError> {
        let mut chain = Vec::new();
        let mut at = marker.to_owned();
        while let Some(link) = self.host.sub_list_link(&at) {
            if chain.len() > MAX_SUPERCLASS_WALK {
                break;
            }
            chain.push((at.clone(), link.clone()));
            at = link.parent;
        }
        let verdict = chain
            .iter()
            .map(|(_, link)| self.host.mod_stamp(&link.parent).verdict(link.expected))
            .find(|verdict| *verdict != ModVerdict::Same)
            .unwrap_or(ModVerdict::Same);
        let reslice_all = |this: &mut Self| -> bool {
            // Outermost first: each view re-reads its parent's current range.
            for (view, link) in chain.iter().rev() {
                if !this.reslice(view, link) {
                    return false;
                }
            }
            true
        };
        match (verdict, point) {
            (ModVerdict::Same, _) => {
                reslice_all(self);
                Ok(SubSync::Ready)
            }
            // A stale view a member does not check: left as it is.
            (_, SubCheck::Never) => Ok(SubSync::Ready),
            (ModVerdict::Changed, SubCheck::Before) => Err(NativeError::UncaughtException {
                class: "java/util/ConcurrentModificationException".into(),
                message: None,
                frame: None,
            }),
            // The work runs over the root's current range, then throws.
            (ModVerdict::Changed, SubCheck::After) if reslice_all(self) => Ok(SubSync::ThrowAfter),
            _ => {
                let answer = self.host.unknown_operand_call(r)?;
                Ok(SubSync::Counted(answer))
            }
        }
    }

    /// Sync a single sub-list (or wrapped view over one, or a root with unknown
    /// contents) that is about to be read by `r` (`toString`, `Arrays.deepToString`,
    /// string concatenation). Returns `Ok(Some(answer))` if the call was counted,
    /// `Err(CME)` if the sub-list is stale, or `Ok(None)` if ready.
    pub(crate) fn sync_sub_list_read(
        &mut self,
        r: &MethodRef,
        value: &Value,
    ) -> Result<Option<Value>, NativeError> {
        if self.host.sub_lists_of_any() == 0 {
            return Ok(None);
        }
        let Some(marker) = self.read_source_marker(value) else {
            return Ok(None);
        };
        if self.host.sub_list_link(&marker).is_some() {
            if let SubSync::Counted(answer) = self.sync_sub_list(r, &marker, SubCheck::Before)? {
                return Ok(Some(answer));
            }
            return Ok(None);
        }
        let root_uncertain = self.mod_count_root(&marker) == marker
            && !self.host.sub_lists_of(&marker).is_empty()
            && self.host.mod_stamp(&marker).contents_unknown;
        if root_uncertain {
            return Ok(Some(self.host.unknown_operand_call(r)?));
        }
        Ok(None)
    }

    /// Sync a sub-list (or wrapped view over one) before `host_value_hash` reads
    /// its elements (`Objects.hashCode`, `Objects.hash`, `Arrays.hashCode`,
    /// `Arrays.deepHashCode`, `List.hashCode`). Returns `Ok(true)` if ready,
    /// `Err(CME)` if stale, or `Ok(false)` if uncertain (leaving the caller to
    /// count once).
    pub(crate) fn sync_sub_list_hash(&mut self, value: &Value) -> Result<bool, NativeError> {
        if self.host.sub_lists_of_any() == 0 {
            return Ok(true);
        }
        let Some(marker) = self.read_source_marker(value) else {
            return Ok(true);
        };
        if self.host.sub_list_link(&marker).is_some() {
            let mut chain = Vec::new();
            let mut at = marker;
            while let Some(link) = self.host.sub_list_link(&at) {
                if chain.len() > MAX_SUPERCLASS_WALK {
                    break;
                }
                chain.push((at.clone(), link.clone()));
                at = link.parent;
            }
            let verdict = chain
                .iter()
                .map(|(_, link)| self.host.mod_stamp(&link.parent).verdict(link.expected))
                .find(|verdict| *verdict != ModVerdict::Same)
                .unwrap_or(ModVerdict::Same);
            return match verdict {
                ModVerdict::Same => {
                    for (view, link) in chain.iter().rev() {
                        if !self.reslice(view, link) {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                ModVerdict::Changed => Err(NativeError::UncaughtException {
                    class: "java/util/ConcurrentModificationException".into(),
                    message: None,
                    frame: None,
                }),
                ModVerdict::Unknown => Ok(false),
            };
        }
        let root_uncertain = self.mod_count_root(&marker) == marker
            && !self.host.sub_lists_of(&marker).is_empty()
            && self.host.mod_stamp(&marker).contents_unknown;
        Ok(!root_uncertain)
    }

    /// Classify how argument `index` (with declared descriptor `param`) of a
    /// host/JDK call `r` uses a collection argument. See [`ArgCollectionUse`]
    /// for the three-way Read / Skip / Count rule and why the default for
    /// unlisted collection-interface parameters is [`ArgCollectionUse::Count`].
    fn classify_host_collection_arg(
        &self,
        r: &MethodRef,
        op: u8,
        receiver: Option<&Value>,
        args: &[Value],
        index: usize,
        param: &str,
    ) -> ArgCollectionUse {
        use ArgCollectionUse::{Count, Read, Skip};

        // 1. JDK collection copy constructors (`<init>(Collection)` / `<init>(SortedSet)`).
        if op == 0xb7 && r.name == "<init>" {
            if index == 0
                && matches!(
                    r.descriptor.as_str(),
                    "(Ljava/util/Collection;)V" | "(Ljava/util/SortedSet;)V"
                )
                && matches!(
                    r.owner.as_str(),
                    "java/util/ArrayList"
                        | "java/util/LinkedList"
                        | "java/util/Vector"
                        | "java/util/concurrent/CopyOnWriteArrayList"
                        | "java/util/HashSet"
                        | "java/util/LinkedHashSet"
                        | "java/util/TreeSet"
                        | "java/util/ArrayDeque"
                        | "java/util/PriorityQueue"
                        | "java/util/concurrent/PriorityBlockingQueue"
                        | "java/util/concurrent/DelayQueue"
                        | "java/util/concurrent/CopyOnWriteArraySet"
                        | "java/util/concurrent/ConcurrentSkipListSet"
                        | "java/util/concurrent/ConcurrentLinkedQueue"
                        | "java/util/concurrent/ConcurrentLinkedDeque"
                        | "java/util/concurrent/LinkedBlockingQueue"
                        | "java/util/concurrent/LinkedBlockingDeque"
                )
            {
                return Read;
            }
            if index == 2
                && r.owner == "java/util/concurrent/ArrayBlockingQueue"
                && r.descriptor == "(IZLjava/util/Collection;)V"
            {
                return Read;
            }
            return if is_collection_param_descriptor(param) {
                Count
            } else {
                Skip
            };
        }

        // 2. Static JDK / Guava / game helpers.
        if op == 0xb8 {
            return match (
                r.owner.as_str(),
                r.name.as_str(),
                r.descriptor.as_str(),
                index,
            ) {
                // Known readers: `List.copyOf` / `Set.copyOf` (`isEmpty()` / `toArray()`).
                ("java/util/List", "copyOf", "(Ljava/util/Collection;)Ljava/util/List;", 0)
                | ("java/util/Set", "copyOf", "(Ljava/util/Collection;)Ljava/util/Set;", 0) => Read,
                // Known readers: Guava copy/builder/conversion factories.
                (
                    "com/google/common/collect/ImmutableList"
                    | "com/google/common/collect/ImmutableSet",
                    "copyOf",
                    desc,
                    0,
                ) if desc.starts_with("(Ljava/util/Collection;")
                    || desc.starts_with("(Ljava/lang/Iterable;") =>
                {
                    Read
                }
                ("com/google/common/collect/Lists", "newArrayList" | "newLinkedList", desc, 0)
                | (
                    "com/google/common/collect/Sets",
                    "newHashSet" | "newLinkedHashSet" | "newConcurrentHashSet" | "immutableEnumSet",
                    desc,
                    0,
                ) if desc.starts_with("(Ljava/lang/Iterable;") => Read,
                // Known reader: `String.valueOf(Object)` calls `toString()`.
                ("java/lang/String", "valueOf", "(Ljava/lang/Object;)Ljava/lang/String;", 0) => {
                    Read
                }
                // `String.join(CharSequence, Iterable)`: `requireNonNull(delimiter)` throws NPE
                // before `iterator()` when the delimiter is null; otherwise reads `elements`.
                (
                    "java/lang/String",
                    "join",
                    "(Ljava/lang/CharSequence;Ljava/lang/Iterable;)Ljava/lang/String;",
                    1,
                ) => {
                    if matches!(args.first(), Some(Value::Ref(None))) {
                        Skip
                    } else {
                        Read
                    }
                }
                // `Objects`: `toString`/`hashCode` read; `requireNonNull*`/`isNull`/`nonNull`/
                // `toIdentityString`/`compare` never read; `equals`/`deepEquals`/`hash` check
                // inside `object_methods.rs`/`list_equality.rs` to preserve `a == b` short-circuit.
                (
                    "java/util/Objects",
                    "toString",
                    "(Ljava/lang/Object;)Ljava/lang/String;"
                    | "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/String;",
                    0,
                )
                | ("java/util/Objects", "hashCode", "(Ljava/lang/Object;)I", 0) => Read,
                (
                    "java/util/Objects",
                    "requireNonNull"
                    | "requireNonNullElse"
                    | "requireNonNullElseGet"
                    | "isNull"
                    | "nonNull"
                    | "toIdentityString"
                    | "equals"
                    | "deepEquals"
                    | "compare"
                    | "hash",
                    _,
                    _,
                ) => Skip,
                // Known non-readers: `Optional.of` / `ofNullable` only store the reference.
                ("java/util/Optional", "of" | "ofNullable", _, 0) => Skip,
                // Known non-reader: `Spliterators.spliterator(Collection, int)` only stores `c`.
                (
                    "java/util/Spliterators",
                    "spliterator",
                    "(Ljava/util/Collection;I)Ljava/util/Spliterator;",
                    0,
                ) => Skip,
                // `Collections`: wrappers (`unmodifiable*`, `synchronized*`, `checked*`) and
                // element holders (`singleton*`, `nCopies`) do NOT read their argument.
                (
                    "java/util/Collections",
                    "unmodifiableCollection"
                    | "unmodifiableSequencedCollection"
                    | "unmodifiableSet"
                    | "unmodifiableSequencedSet"
                    | "unmodifiableSortedSet"
                    | "unmodifiableNavigableSet"
                    | "unmodifiableList"
                    | "synchronizedCollection"
                    | "synchronizedSet"
                    | "synchronizedSortedSet"
                    | "synchronizedNavigableSet"
                    | "synchronizedList"
                    | "checkedCollection"
                    | "checkedSet"
                    | "checkedSortedSet"
                    | "checkedNavigableSet"
                    | "checkedList"
                    | "checkedQueue"
                    | "singleton"
                    | "singletonList"
                    | "nCopies",
                    _,
                    _,
                ) => Skip,
                // `Collections` utility algorithms verified with `javap -c -p` to read.
                (
                    "java/util/Collections",
                    "sort" | "reverse" | "shuffle" | "fill" | "rotate" | "replaceAll" | "swap"
                    | "binarySearch" | "min" | "max" | "frequency" | "enumeration",
                    _,
                    0,
                ) => Read,
                (
                    "java/util/Collections",
                    "copy" | "indexOfSubList" | "lastIndexOfSubList" | "disjoint",
                    _,
                    0 | 1,
                ) => Read,
                ("java/util/Collections", "addAll", _, 0) => {
                    if args.get(1).is_none_or(|elements| {
                        self.owned_array(elements).is_none_or(|a| !a.is_empty())
                    }) {
                        Read
                    } else {
                        Skip
                    }
                }
                // Known readers: Minecraft `Optionull.first*` reads `isEmpty()` / `iterator()`.
                (
                    "net/minecraft/Optionull",
                    "first" | "firstOrDefault" | "firstOrElse",
                    desc,
                    0,
                ) if desc.starts_with("(Ljava/util/Collection;") => Read,
                _ if is_collection_param_descriptor(param) => Count,
                _ => Skip,
            };
        }

        // 3. Instance JDK / library calls that read an object or collection argument.
        match (
            r.owner.as_str(),
            r.name.as_str(),
            r.descriptor.as_str(),
            index,
        ) {
            (
                "java/lang/StringBuilder" | "java/lang/StringBuffer",
                "append",
                "(Ljava/lang/Object;)Ljava/lang/StringBuilder;"
                | "(Ljava/lang/Object;)Ljava/lang/StringBuffer;",
                0,
            )
            | (
                "java/lang/StringBuilder" | "java/lang/StringBuffer",
                "insert",
                "(ILjava/lang/Object;)Ljava/lang/StringBuilder;"
                | "(ILjava/lang/Object;)Ljava/lang/StringBuffer;",
                1,
            )
            | (
                "java/io/PrintStream" | "java/io/PrintWriter",
                "print" | "println",
                "(Ljava/lang/Object;)V",
                0,
            )
            | (
                "com/google/common/base/Joiner",
                "join",
                "(Ljava/lang/Iterable;)Ljava/lang/String;",
                0,
            ) => return Read,
            (
                "com/google/common/collect/ImmutableList$Builder"
                | "com/google/common/collect/ImmutableSet$Builder",
                "addAll",
                desc,
                0,
            ) if desc.starts_with("(Ljava/lang/Iterable;") => return Read,
            _ => {}
        }

        // 4. Bulk operations and `equals` on a host collection receiver.
        if let Some(recv) = receiver
            && let Some(recv_kind) = self.host_collection_kind(recv)
        {
            let recv_unmodifiable =
                expect_ref(recv).is_some_and(|marker| self.host.is_unmodifiable_collection(marker));
            match (r.name.as_str(), r.descriptor.as_str(), index) {
                ("addAll", "(Ljava/util/Collection;)Z", 0)
                | ("addAllAbsent", "(Ljava/util/Collection;)I", 0) => {
                    return if recv_unmodifiable { Skip } else { Read };
                }
                ("addAll", "(ILjava/util/Collection;)Z", 1) => {
                    if recv_unmodifiable {
                        return Skip;
                    }
                    if self.is_copy_on_write_list(recv) {
                        return Read;
                    }
                    return match args.first() {
                        Some(Value::Int(pos))
                            if *pos < 0 || (*pos as usize) > self.element_count(recv) =>
                        {
                            Skip
                        }
                        _ => Read,
                    };
                }
                ("containsAll", "(Ljava/util/Collection;)Z", 0) => return Read,
                ("removeAll" | "retainAll", "(Ljava/util/Collection;)Z", 0) => {
                    return if recv_unmodifiable || self.element_count(recv) == 0 {
                        Skip
                    } else {
                        Read
                    };
                }
                ("equals", "(Ljava/lang/Object;)Z", 0) => {
                    let list_equals = recv_kind == crate::runtime::object_methods::CollectionKind::List
                        && expect_ref(recv).is_none_or(|marker| {
                            crate::runtime::jar_object::collection_class(marker)
                                != "java/util/Collections$UnmodifiableCollection"
                        });
                    return if list_equals { Read } else { Skip };
                }
                _ => {}
            }
        }

        if is_collection_param_descriptor(param) {
            Count
        } else {
            Skip
        }
    }

    /// Sub-lists passed to a host/JDK call: read-verified members sync/check,
    /// non-reading wrappers skip, and any unlisted collection-interface
    /// parameter counts instead of risking a silent stale read. Never runs for
    /// jar bytecode calls.
    fn sync_sub_list_arguments(
        &mut self,
        r: &MethodRef,
        op: u8,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<(String, Value)>, NativeError> {
        if args.is_empty()
            || self.host.sub_lists_of_any() == 0
            || self.will_run_jar_body(r, op, receiver)
        {
            return Ok(None);
        }
        let params = descriptor_arguments(&r.descriptor);
        for (index, arg) in args.iter().enumerate() {
            let Some(marker) = self.read_source_marker(arg) else {
                continue;
            };
            let linked = self.host.sub_list_link(&marker).is_some();
            let root_uncertain = !linked
                && self.mod_count_root(&marker) == marker
                && !self.host.sub_lists_of(&marker).is_empty()
                && self.host.mod_stamp(&marker).contents_unknown;
            if (!linked && !root_uncertain) || receiver == Some(arg) {
                continue;
            }
            let param = params.get(index).map(String::as_str).unwrap_or("");
            match self.classify_host_collection_arg(r, op, receiver, args, index, param) {
                ArgCollectionUse::Skip => continue,
                ArgCollectionUse::Count => {
                    let answer = self.host.unknown_operand_call(r)?;
                    return Ok(Some((marker, answer)));
                }
                ArgCollectionUse::Read => {
                    if linked {
                        if let SubSync::Counted(answer) =
                            self.sync_sub_list(r, &marker, SubCheck::Before)?
                        {
                            return Ok(Some((marker, answer)));
                        }
                    } else {
                        let answer = self.host.unknown_operand_call(r)?;
                        return Ok(Some((marker, answer)));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Sub-lists a string concatenation prints: `toString` iterates them.
    pub(crate) fn sync_sub_list_operands(
        &mut self,
        values: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        if self.host.sub_lists_of_any() == 0 {
            return Ok(None);
        }
        let to_string = MethodRef {
            owner: "java/util/List".into(),
            name: "toString".into(),
            descriptor: "()Ljava/lang/String;".into(),
        };
        for value in values {
            if let Some(answer) = self.sync_sub_list_read(&to_string, value)? {
                return Ok(Some(answer));
            }
        }
        Ok(None)
    }

    /// Re-read a view's range from its parent (a parent's `set` shows).
    fn reslice(&mut self, view: &str, link: &SubListLink) -> bool {
        let parent = crate::runtime::jar_object::stored_value(&link.parent);
        let Ok(elements) = self.collection_elements(&parent) else {
            return false;
        };
        if link.offset + link.size > elements.len() {
            return false;
        }
        let range = elements[link.offset..link.offset + link.size].to_vec();
        self.host
            .replace_mutable_collection(&crate::runtime::jar_object::stored_value(view), range);
        true
    }

    /// Write a `subList` copy into its parent's range; a structural change
    /// (`Some(uncertain)`) bumps the parent, as `root.add`/`root.remove`/
    /// `root.removeRange` do, and the view takes the parent's new counter
    /// (`updateSizeAndModCount`). Up the chain for a sub-list's sub-list.
    fn write_back_sub_list(&mut self, view: &str, structural: Option<bool>) {
        let mut view = view.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(mut link) = self.host.sub_list_link(&view) else {
                return;
            };
            if self.host.is_detached_sub_list(&view) {
                return;
            }
            let parent = crate::runtime::jar_object::stored_value(&link.parent);
            let copy = crate::runtime::jar_object::stored_value(&view);
            let (Ok(content), Ok(mut elements)) = (
                self.collection_elements(&copy),
                self.collection_elements(&parent),
            ) else {
                return;
            };
            if link.offset + link.size > elements.len()
                || (structural.is_none()
                    && elements[link.offset..link.offset + link.size] == content[..])
            {
                return;
            }
            elements.splice(
                link.offset..link.offset + link.size,
                content.iter().cloned(),
            );
            self.host.replace_mutable_collection(&parent, elements);
            if let Some(uncertain) = structural {
                self.bump_mod_count(&link.parent, uncertain);
            }
            link.size = content.len();
            link.expected = self.host.mod_stamp(&link.parent);
            self.host.store_sub_list_link(&view, Some(link.clone()));
            view = link.parent;
        }
    }

    /// Views of `parent` still in step with it see its elements again (a
    /// `set` on the parent shows through them).
    fn refresh_sub_lists_of(&mut self, parent: &str) {
        for (view, link) in self.host.sub_lists_of(parent) {
            if self.host.mod_stamp(parent) == link.expected {
                self.reslice(&view, &link);
                self.refresh_sub_lists_of(&view);
            }
        }
    }
}

impl SubListLink {
    /// The list this view was taken from.
    pub(crate) fn parent(&self) -> &str {
        &self.parent
    }

    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    pub(crate) fn size(&self) -> usize {
        self.size
    }

    pub(crate) fn set_size(&mut self, size: usize) {
        self.size = size;
    }

    pub(crate) fn set_expected(&mut self, expected: ModStamp) {
        self.expected = expected;
    }
}

/// The fail-fast protocol for iterators and spliterators kept outside this
/// module (a `ListIterator`, a stream's source spliterator), the JDK's way:
///
/// ```text
/// let expected = runtime.capture_mod_count(&list);        // at creation
/// ...
/// if !runtime.check_mod_count(r, &list, expected)? { .. }  // in next() /
///                                                          // at forEachRemaining's end
/// // the iterator's own add/remove, applied to the host's row directly:
/// let expected = runtime.own_structural_change(&list);
/// ```
///
/// Calls the interpreter dispatches to the collection (`list.add(x)` in
/// jar code, `list::add`) already move its counter; `own_structural_change`
/// is only for a change the caller makes to the host's row itself.
impl<H: Host> Runtime<'_, H> {
    /// Whether `collection` is a host collection with a `modCount` (its
    /// iterators fail fast). `ArrayDeque`, `CopyOnWriteArrayList` (and its
    /// `COWSubList` views), and the immutable collections have none.
    pub(crate) fn has_mod_count(&self, collection: &Value) -> bool {
        if self.is_copy_on_write_list(collection) {
            return false;
        }
        self.host_collection_class(collection)
            .is_some_and(|class| tracked(&class) && class != "java/util/ArrayDeque")
    }

    /// `expectedModCount = modCount`, of the collection whose counter an
    /// iterator over `collection` checks (a sub-list's or a view's root).
    pub(crate) fn capture_mod_count(&self, collection: &Value) -> ModStamp {
        let marker = expect_ref(collection).map_or("", String::as_str);
        self.host.mod_stamp(&self.mod_count_root(marker))
    }

    /// `if (modCount != expectedModCount) throw new
    /// ConcurrentModificationException()`: `Ok(true)` when unchanged,
    /// `Err` when changed, `Ok(false)` when a member that may or may not
    /// have bumped it ran (the call `r` is then counted).
    pub(crate) fn check_mod_count(
        &mut self,
        r: &MethodRef,
        collection: &Value,
        expected: ModStamp,
    ) -> Result<bool, NativeError> {
        match self.capture_mod_count(collection).verdict(expected) {
            ModVerdict::Same => Ok(true),
            ModVerdict::Changed => Err(NativeError::UncaughtException {
                class: "java/util/ConcurrentModificationException".into(),
                message: None,
                frame: None,
            }),
            ModVerdict::Unknown => self.host.unknown_operand_call(r).map(|_| false),
        }
    }

    /// An iterator's own structural change (`ListIterator.add`/`remove`,
    /// `Iterator.remove`) made to the host's row directly: `modCount++`,
    /// and the new value for `expectedModCount = modCount`.
    pub(crate) fn own_structural_change(&mut self, collection: &Value) -> ModStamp {
        let marker = expect_ref(collection).map_or("", String::as_str);
        let root = self.mod_count_root(marker);
        self.bump_mod_count(&root, false);
        let stamp = self.host.mod_stamp(&root);
        let mut view = marker.to_owned();
        for _ in 0..MAX_SUPERCLASS_WALK {
            let Some(mut link) = self.host.sub_list_link(&view) else {
                break;
            };
            link.set_expected(stamp);
            let parent = link.parent().to_owned();
            self.host.store_sub_list_link(&view, Some(link));
            view = parent;
        }
        stamp
    }
}
