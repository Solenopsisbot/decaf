//! Jar overrides a JDK or fastutil collection member runs that the host, which
//! answers from its own rows, does not.
//!
//! Two shapes reach a jar collection or map through an operand that is not the
//! member's receiver in the host: a map's view, whose members ask the map, and
//! `equals`, whose argument is typed `Object`. Such a call is counted and the
//! host's answer stands, except `equals` of two `java.util` sets, which is run.

use crate::runtime::object_methods::{CollectionKind, EQUALS};
use crate::runtime::{MethodRef, NativeError, Runtime, Value, expect_ref, jar_object};

/// What the views of one kind of map run on the map. `values()` finds by
/// `containsValue` in every one.
struct Views {
    /// The map methods a lookup in `keySet()` runs that the host does not.
    keys: &'static [&'static str],
    /// The same for `entrySet()`.
    entries: &'static [&'static str],
    /// Whether the host's own `entrySet().contains` and `containsAll` run
    /// them, so only a member handed the view skips them.
    entries_run: bool,
    /// Whether a view answers its size through the map's `size`.
    sized: Sized,
    /// Whether `isEmpty` of a view asks the map's.
    empty: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sized {
    /// The view reads a field.
    No,
    /// `size`, and a member that is handed the view and sizes it.
    Asked,
    /// Also the view's own `equals` and `toArray`, and `addAll` of it.
    Walked,
}

/// The table, from the calls Java 25 and fastutil 8.5.18 make for each member.
fn views_of(base: &str) -> Views {
    let views = |keys, entries, sized, empty| Views {
        keys,
        entries,
        entries_run: base == "java/util/concurrent/ConcurrentSkipListMap",
        sized,
        empty,
    };
    let key: &[&str] = &["containsKey"];
    match base {
        // Its `keySet` lookup is run (`tree_map/views.rs`).
        "java/util/TreeMap" => views(&[], &[], Sized::Walked, true),
        "java/util/concurrent/ConcurrentSkipListMap" => views(&[], &["get"], Sized::Asked, true),
        "java/util/concurrent/ConcurrentHashMap" => {
            views(&["containsKey", "get"], &["get"], Sized::Asked, true)
        }
        "java/util/WeakHashMap" => views(key, &[], Sized::Walked, false),
        _ if base.starts_with("it/unimi/") && base.ends_with("ArrayMap") => {
            views(&[], &["containsKey", "get"], Sized::No, false)
        }
        _ if base.starts_with("it/unimi/") && base.ends_with("TreeMap") => {
            views(key, &[], Sized::Walked, false)
        }
        _ => views(key, &[], Sized::No, false),
    }
}

/// The map methods the member `name` of the view `view` of a `base` map runs,
/// called on the view or (`given`) on a library member the view is handed to.
fn view_calls(base: &str, view: &str, name: &str, given: bool) -> Vec<&'static str> {
    let views = views_of(base);
    let lookup = match view {
        "keySet" => views.keys,
        "values" => &["containsValue"],
        "entrySet" => views.entries,
        _ => return Vec::new(),
    };
    let (looks_up, sizes) = match (name, given) {
        ("contains" | "containsAll", false) => (!(view == "entrySet" && views.entries_run), false),
        // `values()` keeps `Object.equals`.
        ("equals", false) if view != "values" => (true, views.sized == Sized::Walked),
        ("removeAll" | "retainAll" | "disjoint", true) => (true, false),
        ("size", false) | ("equals", true) => (false, views.sized != Sized::No),
        ("isEmpty", false) | ("toArray", false) | ("addAll", true) => {
            (false, views.sized == Sized::Walked)
        }
        _ => (false, false),
    };
    let mut calls = if looks_up {
        lookup.to_vec()
    } else {
        Vec::new()
    };
    if sizes {
        calls.push("size");
    }
    if name == "isEmpty" && !given && views.empty {
        calls.push("isEmpty");
    }
    calls
}

/// How `equals` of a set reads its argument, as Java 25 calls it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SetEquals {
    /// `AbstractSet.equals` and fastutil's: its `size`, then its `iterator`.
    Sized,
    /// `containsAll` both ways, asking no size: a `ConcurrentHashMap`'s or
    /// skip list's sets and views.
    Walked,
    /// A copy-on-write set's: its `iterator` alone.
    Iterated,
}

impl SetEquals {
    /// The overrides of the argument it may run besides `size`.
    fn walks(self) -> &'static [&'static str] {
        match self {
            Self::Sized | Self::Iterated => &["iterator"],
            Self::Walked => &["iterator", "contains", "containsAll"],
        }
    }
}

impl<H: crate::runtime::Host> Runtime<'_, H> {
    /// How `equals` of the set `value` (no jar `equals`) reads its argument.
    pub(crate) fn set_equals(&self, value: &Value) -> SetEquals {
        if let Some((_, map)) = self.map_view(value) {
            return if self.concurrent_map(&map) {
                SetEquals::Walked
            } else {
                SetEquals::Sized
            };
        }
        let value = &self.unwrapped(value);
        if self.host.is_chm_set(value) || self.host.is_new_key_set(value) {
            return SetEquals::Walked;
        }
        let base = self.concrete_subclass_hooks(value).map(|(base, _)| base);
        match base
            .or_else(|| self.host_collection_class(value))
            .as_deref()
        {
            Some(
                "java/util/concurrent/ConcurrentSkipListSet"
                | "java/util/concurrent/ConcurrentHashMap$KeySetView",
            ) => SetEquals::Walked,
            Some("java/util/concurrent/CopyOnWriteArraySet") => SetEquals::Iterated,
            _ => SetEquals::Sized,
        }
    }

    /// `value` without its unmodifiable and synchronized wrappers: the
    /// collection whose `equals` theirs runs.
    pub(crate) fn unwrapped(&self, value: &Value) -> Value {
        let mut value = value.clone();
        loop {
            if let Some(inner) = self.host.synchronized_wrapped(&value) {
                value = inner;
                continue;
            }
            let Some(marker) = expect_ref(&value) else {
                return value;
            };
            let behind = self.behind_unmodifiable(marker);
            if behind == *marker {
                return value;
            }
            value = jar_object::stored_value(&behind);
        }
    }

    /// Whether `map` is a `ConcurrentHashMap` or a skip list map.
    fn concurrent_map(&self, map: &Value) -> bool {
        matches!(
            self.host_collection_class(&self.unwrapped(map)).as_deref(),
            Some(
                "java/util/concurrent/ConcurrentHashMap"
                    | "java/util/concurrent/ConcurrentSkipListMap"
            )
        )
    }

    /// The kind of the collection or map `value` is or extends, fastutil's
    /// included.
    fn content_kind(&self, value: &Value) -> Option<CollectionKind> {
        self.host_collection_kind(value).or_else(|| {
            Some(match self.fastutil_collection_kind(value)? {
                "map" => CollectionKind::Map,
                "set" => CollectionKind::Set,
                _ => CollectionKind::List,
            })
        })
    }

    /// The map view behind `value` and its unmodifiable or synchronized
    /// wrappers: its kind and its map.
    fn map_view(&self, value: &Value) -> Option<(String, Value)> {
        let value = self.unwrapped(value);
        let marker = expect_ref(&value)?;
        let kind = self.host.view_copy_kind(marker)?;
        let source = self.host.view_copy_source(marker)?;
        let map = self.root_map_of_view(jar_object::stored_value(&source)).0;
        Some((kind, map))
    }

    /// The view `value` of a jar map: its kind, the map's base class and what
    /// the jar overrides of it.
    fn jar_view(&self, value: &Value) -> Option<(String, String, Vec<String>)> {
        let (view, map) = self.map_view(value)?;
        let (base, hooks) = self.concrete_subclass_hooks(&map)?;
        Some((view, base, hooks))
    }

    /// Whether the member `name` runs an override of the map behind the view
    /// `value` that the host does not.
    fn view_skips_override(&self, value: &Value, name: &str, given: bool) -> bool {
        self.jar_view(value).is_some_and(|(view, base, hooks)| {
            view_calls(&base, &view, name, given)
                .iter()
                .any(|call| hooks.iter().any(|hook| hook == call))
        })
    }

    /// Whether `new owner(value)` asks an overridden `size` of the map behind
    /// the view `value`, as Java 25 does.
    fn constructor_skips_override(&self, owner: &str, value: &Value) -> bool {
        self.jar_view(value).is_some_and(|(_, base, hooks)| {
            let sized = views_of(&base).sized;
            let asks = match owner {
                // These copy by `toArray`,
                "java/util/ArrayList"
                | "java/util/LinkedList"
                | "java/util/Vector"
                | "java/util/PriorityQueue"
                | "java/util/concurrent/CopyOnWriteArrayList"
                | "java/util/concurrent/CopyOnWriteArraySet"
                | "java/util/concurrent/PriorityBlockingQueue" => sized == Sized::Walked,
                // and these by walking, which a `TreeMap`'s view asks nothing.
                "java/util/concurrent/ConcurrentSkipListSet"
                | "java/util/concurrent/ConcurrentLinkedQueue"
                | "java/util/concurrent/ConcurrentLinkedDeque"
                | "java/util/concurrent/LinkedBlockingQueue"
                | "java/util/concurrent/LinkedBlockingDeque" => {
                    sized == Sized::Walked && base != "java/util/TreeMap"
                }
                _ => sized != Sized::No,
            };
            asks && hooks.iter().any(|hook| hook == "size")
        })
    }

    /// The length of the collection or view `value`, unless a jar member may
    /// answer otherwise than the rows held.
    fn plain_len(&self, value: &Value) -> Option<usize> {
        if self.overrides_for_equals(value) {
            return None;
        }
        self.host.collection_len(value)
    }

    /// Whether `a.equals(b)` runs an override of the map behind the view `a` or
    /// `b` that the host does not.
    fn view_equals_skips_override(&self, a: &Value, b: &Value) -> bool {
        let no_set = |value: &Value| match self.content_kind(value) {
            Some(kind) => kind != CollectionKind::Set,
            // A string or a box; a jar object that is no `Set`.
            None => self.known_instance_of(value, "java/util/Set") == Some(false),
        };
        // `o == this`, and anything but two sets, run nothing.
        if a == b || self.unwrapped(a) == *b || *b == Value::Ref(None) || no_set(a) || no_set(b) {
            return false;
        }
        // A set that asks no size walks both ways round. `AbstractSet` asks
        // both sizes and walks only a set of its own size.
        let sized = self.set_equals(a) == SetEquals::Sized;
        let (mine, theirs) = (self.plain_len(a), self.plain_len(b));
        let looks = if sized {
            mine != Some(0) && mine.zip(theirs).is_none_or(|(mine, theirs)| mine == theirs)
        } else {
            theirs != Some(0)
        };
        let runs = |value: &Value, given: bool| {
            self.jar_view(value).is_some_and(|(view, base, hooks)| {
                view_calls(&base, &view, "equals", given)
                    .iter()
                    .filter(|call| match **call {
                        // The argument's, which a set that asks none leaves
                        // to a `WeakHashMap`'s iteration.
                        "size" => !given || sized || base == "java/util/WeakHashMap",
                        _ => looks,
                    })
                    .any(|call| hooks.iter().any(|hook| hook == call))
            })
        };
        runs(a, false) || runs(b, true)
    }

    /// Whether `a.equals(b)` is the `equals` of a `java.util` set, which
    /// [`Self::abstract_set_equals`] runs, the argument's own members included.
    /// An identity set is compared by `identity_collection_equals`, a jar
    /// `equals` runs as bytecode, and a jar receiver with a `containsAll` of its
    /// own asks that.
    fn runs_set_equals(&self, a: &Value, b: &Value) -> bool {
        self.host_collection_kind(a) == Some(CollectionKind::Set)
            && self.host_collection_kind(b) == Some(CollectionKind::Set)
            && self.identity_collection_kind(a).is_none()
            && self.identity_set_from_map_root(a).is_none()
            && !self.own_equals(a)
            && !self
                .concrete_subclass_hooks(a)
                .is_some_and(|(_, hooks)| hooks.iter().any(|hook| hook == "containsAll"))
    }

    /// Whether `value` is a jar collection that overrides what an `equals`
    /// given it may run.
    fn overrides_for_equals(&self, value: &Value) -> bool {
        // The kind first: most arguments are no collection.
        self.content_kind(value).is_some()
            && self
                .concrete_subclass_hooks(value)
                .is_some_and(|(_, hooks)| {
                    hooks.iter().any(|hook| {
                        matches!(
                            hook.as_str(),
                            "size" | "iterator" | "contains" | "containsAll"
                        )
                    })
                })
    }

    /// Whether `b` answers as a set by members of its own: a jar `Set`, or a
    /// jar collection that overrides one an `equals` may run.
    pub(crate) fn has_set_members(&self, b: &Value) -> bool {
        self.host_collection_kind(b).is_none() || self.overrides_for_equals(b)
    }

    /// Whether `value.equals` is a jar's own method.
    fn own_equals(&self, value: &Value) -> bool {
        self.interpreted_object_class(value)
            .and_then(|class| self.member_owner(&class, "equals", EQUALS))
            .is_some_and(|(_, jar)| jar)
    }

    /// Whether `b` is a jar `Set`, `List` or `Map` that extends no collection,
    /// so it is compared by its own members, which the host runs for neither a
    /// fastutil `a` nor, where `b` has state, a set that is not `AbstractSet`.
    fn passes_over_members(&self, a: &Value, b: &Value) -> bool {
        let Some(kind) = self.content_kind(a) else {
            return false;
        };
        let interface = match kind {
            CollectionKind::List => "java/util/List",
            CollectionKind::Set => "java/util/Set",
            CollectionKind::Map => "java/util/Map",
        };
        self.interpreted_object_class(b).is_some()
            && self.known_instance_of(b, interface) == Some(true)
            && (self.fastutil_collection_kind(a).is_some()
                || kind == CollectionKind::Set
                    && self.set_equals(a) != SetEquals::Sized
                    && self.stateless_jar_object(b).is_none())
            && !self.own_equals(a)
    }

    /// Whether the host's direct `a.equals(b)` asks the sorted or other map
    /// `b` for its keys, as `sorted_map_equals` does: not through a wrapper
    /// of a map that is not sorted.
    fn asks_as_sorted(&self, a: &Value, b: &Value) -> bool {
        let map = self.unwrapped(a);
        let sorted = matches!(
            self.host_collection_class(&map).as_deref(),
            Some("java/util/TreeMap" | "java/util/concurrent/ConcurrentSkipListMap")
        );
        (map == *a || sorted) && self.compares_as_sorted(&map, b)
    }

    /// The class of the list `value` is a `subList` of, through wrappers.
    fn root_list_class(&self, value: &Value) -> Option<String> {
        let mut list = self.unwrapped(value);
        while let Some(link) = expect_ref(&list).and_then(|marker| self.host.sub_list_link(marker))
        {
            list = self.unwrapped(&jar_object::stored_value(link.parent()));
        }
        self.host_collection_class(&list)
    }

    /// Whether `a.equals(b)` runs a jar override that the host does not: what
    /// the receiver's `equals` calls on the argument, and a fastutil
    /// receiver's `size`. A `java.util` receiver's own overrides are its
    /// callbacks (`jar_operands.rs`), a jar `equals` runs as bytecode, and the
    /// `equals` of two `java.util` sets is run by the calls themselves. So is a
    /// sorted map's `get` in a `direct` call, not where `a` is compared as an
    /// element.
    pub(crate) fn equals_skips_override(&self, a: &Value, b: &Value, direct: bool) -> bool {
        if a == b {
            return false;
        }
        // The kinds first: most values compared are no collection.
        let Some(kind) = self.content_kind(b) else {
            return self.passes_over_members(a, b);
        };
        if self.content_kind(a) != Some(kind) || self.runs_set_equals(a, b) {
            return false;
        }
        let hooked = |value: &Value| self.concrete_subclass_hooks(value);
        let mine = hooked(a).filter(|(base, _)| base.starts_with("it/unimi/"));
        let theirs = hooked(b);
        if mine.is_none() && theirs.is_none() || self.own_equals(a) {
            return false;
        }
        let has = |hooks: &Option<(String, Vec<String>)>, name: &str| {
            hooks
                .as_ref()
                .is_some_and(|(_, hooks)| hooks.iter().any(|hook| hook == name))
        };
        let fastutil = self.fastutil_collection_kind(a).is_some();
        let sized = has(&mine, "size") || has(&theirs, "size");
        let len = self.host.collection_len(a);
        let same_len = len == self.host.collection_len(b);
        match kind {
            // `abstract_set_equals` asks an identity set's argument for its
            // `size`, but walks the rows the host holds.
            CollectionKind::Set if self.identity_set_from_map_root(a).is_some() => {
                has(&theirs, "iterator") && (same_len || has(&theirs, "size"))
            }
            CollectionKind::Set => {
                let reads = self.set_equals(a);
                // `AbstractSet` walks only a set of its own size.
                sized && reads == SetEquals::Sized
                    || (same_len || reads != SetEquals::Sized)
                        && reads.walks().iter().any(|name| has(&theirs, name))
            }
            // A concurrent map asks no size, and `get` only for a key of its
            // own. A skip list map walks the argument first. A
            // `ConcurrentHashMap` walks it only once every key was found, which
            // a plain hash map with fewer keys cannot do.
            CollectionKind::Map if self.concurrent_map(a) => {
                let looks_up_first = self.host_collection_class(&self.unwrapped(a)).as_deref()
                    == Some("java/util/concurrent/ConcurrentHashMap");
                let short = looks_up_first
                    && theirs.as_ref().is_some_and(|(base, _)| {
                        matches!(
                            base.as_str(),
                            "java/util/HashMap"
                                | "java/util/LinkedHashMap"
                                | "java/util/concurrent/ConcurrentHashMap"
                        )
                    })
                    && matches!(
                        (len, self.host.collection_len(b)),
                        (Some(mine), Some(theirs)) if theirs < mine
                    );
                let asked = direct && self.asks_as_sorted(a, b);
                len != Some(0) && has(&theirs, "get") && !asked
                    || has(&theirs, "entrySet") && !short
            }
            CollectionKind::Map => {
                let asked = direct && self.asks_as_sorted(a, b);
                let entries = same_len && len != Some(0) && !asked;
                sized
                    || entries
                        && if fastutil {
                            has(&theirs, "entrySet")
                        } else {
                            has(&theirs, "get")
                                || has(&theirs, "containsKey")
                                    && self.collection_elements(a).is_ok_and(|rows| {
                                        rows.iter()
                                            .skip(1)
                                            .step_by(2)
                                            .any(|value| *value == Value::Ref(None))
                                    })
                        }
            }
            // fastutil's lists compare sizes first, the JDK's walk iterators.
            CollectionKind::List => {
                // These keep `AbstractList.equals`, which takes both sides'
                // `listIterator`.
                let sequential = fastutil
                    || matches!(
                        self.root_list_class(a).as_deref(),
                        Some(
                            "java/util/LinkedList"
                                | "java/util/Vector"
                                | "java/util/Stack"
                                | "java/util/Arrays$ArrayList"
                                | "java/util/Collections$SingletonList"
                        )
                    );
                let linked = theirs
                    .as_ref()
                    .is_some_and(|(base, _)| base == "java/util/LinkedList");
                fastutil && sized
                    || has(&theirs, "listIterator") && (sequential || linked)
                    || has(&theirs, "iterator") && !sequential
            }
        }
    }

    /// Count `r` where Java runs a jar override for it that the host does not.
    /// `equals` of two `java.util` sets is run here instead, so the answer is
    /// returned.
    pub(crate) fn count_skipped_overrides(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let name = r.name.as_str();
        if !matches!(
            name,
            "contains"
                | "containsAll"
                | "equals"
                | "size"
                | "isEmpty"
                | "toArray"
                | "removeAll"
                | "retainAll"
                | "addAll"
                | "disjoint"
                | "<init>"
        ) {
            return Ok(None);
        }
        let equals = name == "equals" && r.descriptor == "(Ljava/lang/Object;)Z";
        if equals
            && let (Some(receiver), [other]) = (receiver, args)
            && self.overrides_for_equals(other)
            && self.runs_set_equals(receiver, other)
            && self.uncertain_reachable(receiver, r).is_none()
            && self.uncertain_reachable(other, r).is_none()
        {
            let equal = self.abstract_set_equals(receiver, other)?;
            return Ok(Some(Value::Int(i32::from(equal))));
        }
        // `Objects.equals(a, b)` is `a.equals(b)`.
        let pair = match (receiver, args) {
            (Some(a), [b]) if equals => Some((a, b)),
            (None, [a, b]) if name == "equals" && r.owner == "java/util/Objects" => Some((a, b)),
            _ => None,
        };
        let views = if let Some((a, b)) = pair {
            self.view_equals_skips_override(a, b)
        } else if name == "<init>" {
            args.iter()
                .any(|value| self.constructor_skips_override(&r.owner, value))
        } else {
            // An empty argument is asked for nothing.
            let own = !(name == "containsAll"
                && matches!(args, [other] if self.plain_len(other) == Some(0)))
                && receiver.is_some_and(|value| self.view_skips_override(value, name, false));
            own || args.iter().any(|value| {
                // A set no larger than the view asks the view's `contains`; a
                // larger or empty one does not.
                let asks = !matches!(name, "removeAll" | "retainAll")
                    || receiver.is_none_or(|receiver| {
                        let len = self.host.collection_len(receiver);
                        len != Some(0)
                            && (self.content_kind(receiver) != Some(CollectionKind::Set)
                                || name == "retainAll"
                                || len <= self.host.collection_len(value))
                    });
                asks && self.view_skips_override(value, name, true)
            })
        };
        let skipped = equals
            && matches!((receiver, args), (Some(receiver), [other]) if self.equals_skips_override(receiver, other, true));
        if views || skipped {
            self.host.unknown_operand_call(r)?;
        }
        Ok(None)
    }
}
