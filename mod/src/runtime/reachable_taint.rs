//! Invalidate collections an opaque callee can reach (#603). This walk only
//! reads stored state: it never invokes Java, recursively or otherwise.

use super::*;

// A static field-like sentinel survives resident-heap collection. It uses the
// same uncertainty flag and read gates as individually tainted collections.
pub(crate) const ALL_UNCERTAIN: &str = "<counted-reachability-bound>";
pub(crate) const STATICS_SCANNED: &str = "<counted-static-graph-scanned>";
const MAX_EDGES: usize = 4096;

enum Reach {
    Collections,
    BuilderOperands,
    BuilderOperandsAndStatics,
}

/// The edge is for the reachability walk only. The result remains opaque.
pub(super) fn with_builder_alias(value: Value, alias: Option<Value>) -> Value {
    match (value, alias) {
        (Value::Host(h), Some(builder)) if h.kind() == HostKind::UnknownValue => {
            Value::Host(h.with_builder_alias(builder))
        }
        (value, _) => value,
    }
}

#[derive(Default)]
struct Walk {
    pending: Vec<Value>,
    seen: BTreeSet<String>,
    edges: usize,
    exhausted: bool,
}

impl Walk {
    fn push(&mut self, value: &Value) -> bool {
        if self.edges == MAX_EDGES {
            self.exhausted = true;
            return true;
        }
        self.edges += 1;
        // Charge every edge to keep wide graphs bounded, but do not clone
        // primitive leaves or potentially very large plain String values.
        match value {
            Value::Host(_) => {}
            Value::Ref(Some(text)) if !value_class::is_plain_string(text) => {}
            _ => return false,
        }
        self.pending.push(value.clone());
        false
    }

    fn extend<'a>(&mut self, values: impl IntoIterator<Item = &'a Value>) {
        for value in values {
            if self.push(value) {
                break;
            }
        }
    }
}

impl<H: Host> Runtime<'_, H> {
    /// Modeled reference writes may add an edge without counting. Shared by
    /// normal dispatch completion and calls deferred out of the dispatcher.
    #[inline(never)]
    pub(crate) fn invalidate_static_graph_after_known_call(
        &mut self,
        before: usize,
        args: &[Value],
    ) {
        if self.host.counted_unknown_calls() == before
            && args
                .iter()
                .any(|v| matches!(v, Value::Host(_) | Value::Ref(Some(_))))
        {
            self.fields.remove(STATICS_SCANNED);
        }
    }

    /// Mutable entries have state of their own even without a backing map.
    /// Immutable entries still expose their children to the reachability walk.
    #[inline(never)]
    pub(crate) fn mutable_entry_reachable(&self, value: &Value) -> bool {
        if let Value::Host(handle) = value
            && host_map_entry::is_entry(value)
        {
            return !matches!(
                host_map_entry::entry_class(handle.key()),
                host_map_entry::KEY_VALUE_HOLDER | host_map_entry::SIMPLE_IMMUTABLE_ENTRY
            );
        }
        jar_object::object_class(value)
            .is_some_and(|class| self.jar_extends(class, host_map_entry::SIMPLE_ENTRY))
    }

    /// Neutral collection results are marked at creation by the host. Keep
    /// their possible backing provenance at the boundary. A modeled call may
    /// count while returning known rows (e.g. the loader's known mod list),
    /// so a method counter alone does not identify an unknown result.
    #[inline(never)]
    pub(crate) fn taint_counted_collection_result(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
        result: &Value,
    ) {
        if (self.host_collection_kind(result).is_none() && !self.host.holds_collection(result))
            || !self.collection_uncertain(result)
        {
            return;
        }
        self.mark_collection_uncertain(result);
        if let Some(marker) = expect_ref(result) {
            let source = receiver.into_iter().chain(args).find_map(|value| {
                if self.host_collection_kind(value).is_some() || self.host.holds_collection(value) {
                    expect_ref(value).filter(|key| *key != marker).cloned()
                } else {
                    None
                }
            });
            if let Some(source) = source
                && self.host.view_copy_source(marker).is_none()
            {
                self.host.note_view_copy(marker, &source);
                self.host.note_view_kind(marker, &r.name);
            }
            self.host.mark_host_collection_uncertain(marker);
        }
    }

    /// An inherited host member is counted under its resolved superclass,
    /// while earlier model stages use the symbolic owner at the call site.
    /// Track both without mistaking a different, nested callee for this one.
    #[inline(never)]
    pub(crate) fn counted_boundary_calls(
        &self,
        r: &MethodRef,
        op: u8,
        receiver: Option<&Value>,
    ) -> usize {
        if self.host.counted_unknown_calls() == 0 {
            return 0;
        }
        let direct = self.host.counted_unknown_method_calls(r);
        let Some((owner, false)) = self.dispatch_owner(r, op, receiver) else {
            return direct;
        };
        if owner == r.owner {
            return direct;
        }
        direct.saturating_add(self.host.counted_unknown_method_calls(&MethodRef {
            owner,
            name: r.name.clone(),
            descriptor: r.descriptor.clone(),
        }))
    }

    /// JDK 25 SetFromMap's constructor only calls isEmpty() and keySet().
    /// These concrete JDK maps cannot dispatch either call to user code.
    /// Its unsupported result stays counted; a jar subclass or delegate does
    /// not qualify, even if it inherits a modeled map implementation.
    #[inline(never)]
    fn counted_factory_cannot_mutate(&self, r: &MethodRef, args: &[Value]) -> bool {
        r.owner == "java/util/Collections"
            && r.name == "newSetFromMap"
            && r.descriptor == "(Ljava/util/Map;)Ljava/util/Set;"
            && args
                .first()
                .and_then(jar_object::object_class)
                .is_some_and(|class| {
                    matches!(
                        class,
                        "java/util/HashMap"
                            | "java/util/LinkedHashMap"
                            | "java/util/IdentityHashMap"
                            | "java/util/TreeMap"
                            | "java/util/WeakHashMap"
                            | "java/util/concurrent/ConcurrentHashMap"
                    )
                })
    }

    #[inline(never)]
    pub(crate) fn taint_counted_reachable(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) {
        // A counted call cannot mutate what it cannot reach. Members on the
        // shared pure-JDK allow-list (`pure_jdk.rs`) run no user code: a
        // static `Math.clamp` over floats reaches nothing, so it must not walk
        // every static (#603 F3). `Thread.setUncaughtExceptionHandler` only
        // stores its handler in the thread (F4); record that edge, as a
        // `putfield` would, so a later opaque call on the thread still reaches
        // the handler's captures, and drop the static-graph cache because a
        // reference write may have added an edge to it.
        match self.pure_jdk_call(r, receiver, args) {
            Some(crate::runtime::pure_jdk::PureJdkCall::ReachesNothing) => return,
            Some(crate::runtime::pure_jdk::PureJdkCall::StoresField { key, value }) => {
                self.fields.insert(key, value);
                self.fields.remove(STATICS_SCANNED);
                return;
            }
            None => {}
        }
        // The collection read-only exemption is only proven for a known
        // host receiver and keys whose hash/equals cannot run user code.
        // A jar's opaque iterator(), or a Guava get with a jar key, can mutate
        // collections held in fields just like any other opaque method.
        let known_read_only = !guava_multimap::counted_call_may_mutate(r)
            && args.iter().all(|arg| match arg {
                Value::Int(_)
                | Value::Long(_)
                | Value::Float(_)
                | Value::Boxed(_)
                | Value::Ref(None) => true,
                Value::Ref(Some(text)) => value_class::is_plain_string(text),
                _ => false,
            })
            && receiver.is_some_and(|value| {
                !jar_object::object_class(value).is_some_and(|class| {
                    self.class(class).is_some() && !self.host.models_class(class)
                }) && (self.host_collection_class(value).is_some()
                    || guava_multimap::source_for_value(self, value).is_some())
            });
        // A host-created vanilla placement context's hand getter only reads
        // its own field. Its value is not modeled, but it cannot run a jar
        // override or mutate jar statics. Never extend this to jar receivers.
        let context_hand_read = r.name == "getHand"
            && r.descriptor.starts_with("()L")
            && args.is_empty()
            && matches!(
                r.owner.as_str(),
                "net/minecraft/world/item/context/UseOnContext"
                    | "net/minecraft/world/item/context/BlockPlaceContext"
                    | "net/minecraft/world/item/context/DirectionalPlaceContext"
            )
            && matches!(receiver, Some(Value::Host(handle))
                if handle.kind() == HostKind::GameTransient
                    && handle.key().starts_with(PLACEMENT_CONTEXT_PREFIX));
        // Loader-owned metadata reads immutable document fields. Missing
        // metadata is counted for its value, not for possible user callbacks.
        let metadata_read = r.owner == "net/fabricmc/loader/api/metadata/ModMetadata"
            && args.is_empty()
            && matches!(
                r.name.as_str(),
                "getProvides"
                    | "getAuthors"
                    | "getContributors"
                    | "getLicense"
                    | "getDependencies"
                    | "getVersion"
            )
            && matches!(receiver, Some(Value::Host(handle))
                if handle.kind() == HostKind::FabricModMetadata);
        // These operations cannot invoke user code or change their operands.
        // Every other opaque call is treated as a possible mutation.
        if self.counted_factory_cannot_mutate(r, args)
            || known_read_only
            || context_hand_read
            || metadata_read
            || matches!(
                (r.owner.as_str(), r.name.as_str(), r.descriptor.as_str()),
                (
                    "java/lang/System",
                    "identityHashCode",
                    "(Ljava/lang/Object;)I"
                ) | ("java/lang/Object", "getClass", "()Ljava/lang/Class;")
            )
        {
            return;
        }
        self.walk_counted_references(receiver, args, Reach::Collections);
    }

    pub(super) fn forget_reflected_builder(
        &mut self,
        method: &host_reflect::Member,
        receiver: &Value,
        args: Option<&[Value]>,
    ) -> Option<Value> {
        let target = MethodRef {
            owner: method.class.clone(),
            name: method.name.clone(),
            descriptor: method.descriptor.clone().unwrap_or_default(),
        };
        if target.owner == entity_builder::ENTITY_BUILDER {
            return self.forget_skipped_builder_call(&target, receiver);
        }
        if matches!(receiver, Value::Host(h) if h.kind() == HostKind::Callback) {
            return self.forget_function_call(&target, receiver, args);
        }
        // getMethod can name a library interface while invoke dispatches to
        // a jar override. Its receiver and statics remain reachable even
        // when the argument array itself is opaque.
        if self.jar_receiver(receiver) {
            self.walk_counted_references(
                Some(receiver),
                args.unwrap_or_default(),
                Reach::BuilderOperandsAndStatics,
            );
        }
        None
    }

    fn jar_receiver(&self, value: &Value) -> bool {
        jar_object::object_class(value).is_some_and(|class| self.class(class).is_some())
    }

    fn forget_skipped_builder_call(
        &mut self,
        target: &MethodRef,
        receiver: &Value,
    ) -> Option<Value> {
        // A previous skipped fluent call may be the only route back to
        // an unbound reference's receiver.
        let builder = match receiver {
            Value::Host(h) if h.kind() == HostKind::UnknownValue => h.held().first(),
            value => Some(value),
        };
        match (target.name.as_str(), builder) {
            ("requiredFeatures", Some(value)) => {
                self.host.forget_refused_entity_features(target, value)
            }
            // As on the direct path, the immune tag has no modelled getter.
            ("immuneTo", _) => {}
            (
                "build" | "toString" | "hashCode" | "equals" | "getClass" | "notify" | "notifyAll"
                | "wait",
                _,
            ) => return None,
            _ => self.host.forget_callback_builder(builder, Some(target)),
        }
        let value = builder?;
        let Value::Host(handle) = value else {
            return None;
        };
        (handle.kind() == HostKind::JarObject
            && handle.class() == Some(entity_builder::ENTITY_BUILDER))
        .then(|| value.clone())
    }

    /// Run before the outer count, which can return a strict host error.
    pub(super) fn forget_skipped_callback(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Value> {
        if r.owner == entity_builder::ENTITY_BUILDER {
            return self.forget_skipped_builder_call(r, receiver);
        }
        if r.owner == host_reflect::METHOD
            && r.name == "invoke"
            && let Some(member) = host_reflect::method_of(receiver)
            && let Some(object) = args.first()
        {
            // A user method can be skipped because either the receiver
            // or its argument array is opaque. Keep the other roots.
            if self.class(&member.class).is_some() && member.class != entity_builder::ENTITY_BUILDER
            {
                self.walk_counted_references(
                    Some(object),
                    &args[1..],
                    Reach::BuilderOperandsAndStatics,
                );
                return None;
            }
            let actual = args
                .get(1)
                .and_then(|array| self.array(array).ok())
                .map(|v| v.into_owned());
            return self.forget_reflected_builder(&member, object, actual.as_deref());
        }
        self.forget_function_call(r, receiver, Some(args))
    }

    fn forget_function_call(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: Option<&[Value]>,
    ) -> Option<Value> {
        let Value::Host(handle) = receiver else {
            return None;
        };
        if handle.kind() != HostKind::Callback {
            return None;
        }
        // Composing or inspecting a function does not execute it. The
        // symbolic owner at the use site need not declare the SAM itself.
        let callback = match handle.row() {
            Some(callback_marker::Row::Lambda {
                callback,
                site_name: Some(name),
                ..
            }) => {
                let instance = usize::from(matches!(callback.ref_kind, Some(5 | 7 | 9)));
                if name != &r.name
                    || args.is_some_and(|args| {
                        args.len() + callback.captures.len()
                            != arg_count(&callback.target.descriptor) + instance
                    })
                {
                    return None;
                }
                Some(callback)
            }
            row if is_jdk_functional_method(r)
                || self
                    .class(&r.owner)
                    .and_then(|c| c.method(&r.name, &r.descriptor))
                    .is_some_and(|m| m.access & 0x0400 != 0) =>
            {
                match row {
                    Some(callback_marker::Row::Lambda { callback, .. }) => Some(callback),
                    _ => None,
                }
            }
            _ => return None,
        };
        if let Some(callback) = callback
            && matches!(callback.ref_kind, Some(5 | 7 | 9))
            && callback.target.owner == entity_builder::ENTITY_BUILDER
        {
            if let Some(builder) = callback.captures.first().or_else(|| args?.first()) {
                return self.forget_skipped_builder_call(&callback.target, builder);
            }
            self.host
                .forget_callback_builder(None, Some(&callback.target));
            return None;
        }
        // A jar lambda can also change builders held through its statics.
        // An outside method reference sees its captures and arguments.
        let scope = match callback {
            // For method::invoke, the declaration is in the JDK. The
            // reflected method may belong to this jar. Merely comparing
            // a Method or passing it as data does not call its body.
            Some(c)
                if c.target.owner == host_reflect::METHOD
                    && c.target.name == "invoke"
                    && c.captures
                        .first()
                        .or_else(|| args?.first())
                        .and_then(host_reflect::method_of)
                        .is_some_and(|m| self.class(&m.class).is_some()) =>
            {
                Reach::BuilderOperandsAndStatics
            }
            Some(c) if self.class(&c.target.owner).is_none() => Reach::BuilderOperands,
            _ => Reach::BuilderOperandsAndStatics,
        };
        self.walk_counted_references(Some(receiver), args.unwrap_or_default(), scope);
        None
    }

    fn add_builder_statics(&self, walk: &mut Walk) {
        // Primitive and plain string statics cannot lead to builders.
        // Keep the ordinary collection walk's edge limit unchanged.
        walk.extend(self.static_fields.values().filter(|value| match value {
            Value::Host(_) => true,
            Value::Ref(Some(text)) => !value_class::is_plain_string(text),
            _ => false,
        }));
    }

    #[inline(never)]
    fn walk_counted_references(&mut self, receiver: Option<&Value>, args: &[Value], scope: Reach) {
        let builders_only = !matches!(scope, Reach::Collections);
        if builders_only && !self.host.has_callback_builders() {
            return;
        }
        let mut walk = Walk::default();
        let mut outside = matches!(scope, Reach::BuilderOperands);
        if outside
            && let Some(Value::Host(h)) = receiver
            && let Some(row) = h.row()
        {
            // Start at the method reference's operands. The reference
            // itself is not evidence that it can dispatch back into the jar.
            walk.extend(row.values());
        } else {
            walk.extend(receiver);
        }
        walk.extend(args);
        // Cache the escape graph until a reference write can add an edge.
        // Once tainted, its collections stay uncertain on subsequent calls.
        let graph_epoch = self.host.reachability_epoch() as i64;
        if builders_only {
            // The producer of the opaque argument may already have scanned
            // these statics for collections. That says nothing about builders.
            if matches!(scope, Reach::BuilderOperandsAndStatics) {
                self.add_builder_statics(&mut walk);
            }
        } else if self.fields.get(STATICS_SCANNED) != Some(&Value::Long(graph_epoch)) {
            walk.extend(self.static_fields.values());
            self.fields
                .insert(STATICS_SCANNED.into(), Value::Long(graph_epoch));
        }
        while !walk.exhausted {
            let Some(value) = walk.pending.pop() else {
                return;
            };
            // Function::apply can dispatch to a captured lambda or jar
            // override. Include statics as soon as such an operand is reachable.
            if outside
                && (matches!(&value, Value::Host(h) if h.kind() == HostKind::Callback)
                    || self.jar_receiver(&value))
            {
                outside = false;
                self.add_builder_statics(&mut walk);
            }
            let marker = match &value {
                Value::Host(handle) => handle.key(),
                Value::Ref(Some(text)) if !value_class::is_plain_string(text) => text,
                _ => continue,
            };
            let visit_key = match &value {
                Value::Host(handle) => format!(
                    "{:?}:{marker}:{:p}:{:p}",
                    handle.kind(),
                    handle.row().map_or(std::ptr::null(), std::ptr::from_ref),
                    handle.held().as_ptr()
                ),
                _ => marker.to_owned(),
            };
            if !walk.seen.insert(visit_key) {
                continue;
            }
            // review17 F1 rule (b): a property builder this callee can reach may have had any
            // setter run on it, so its record stops answering.
            if builders_only {
                self.host.forget_callback_builder(Some(&value), None);
            } else if let Some(host) = self.host.as_std_host_mut() {
                host.counted_call_reached(&value);
            }

            // Rows retain exact captures even when a callback's printable key
            // has been shortened. Held values cover entries, optionals and pairs.
            if let Value::Host(handle) = &value {
                // #721 review: a register this opaque callee can reach may have
                // been handed to `register(IEventBus)` outside the host's view, so
                // its entries' membership must count, not answer `Unregistered`.
                if !builders_only
                    && handle.kind() == HostKind::DeferredRegister
                    && let Some(host) = self.host.as_std_host_mut()
                {
                    host.note_deferred_register_escape(handle.key());
                }
                if let Some(row) = handle.row() {
                    walk.extend(row.values());
                } else if handle.kind() == HostKind::Callback {
                    // A legacy or unresolved callback may only have a bounded
                    // encoded key. An unreadable capture list is not empty.
                    if let Some(Ok(callback)) = callback_marker::read_lambda(&value) {
                        walk.extend(&callback.captures);
                    } else {
                        walk.exhausted = true;
                    }
                }
                walk.extend(handle.held());
                // A method reference can capture an iterator (e.g. it::remove)
                // whose backing collection is just as reachable as a direct capture.
                let origin = match handle.kind() {
                    HostKind::Iterator => self.host.host_iterator_origin(handle.key()),
                    HostKind::ListIterator => self.host.list_iterator_source(handle.key()),
                    HostKind::Enumeration => self.host.enumeration_source(handle.key()),
                    HostKind::Spliterator => self.pipelines.splits.source_of(handle.key()),
                    _ => None,
                };
                walk.extend(origin.as_ref());
            }
            if self.is_live_stream(marker) {
                let root = self.pipelines.root_stream(marker);
                for origin in self.pipelines.source_origins(root).into_iter().flatten() {
                    walk.push(&origin);
                }
            }
            if let Some(key) = host_array::array_key(&value) {
                // A shared empty array (`<class>#empty`, an unmodelled call's array answer or
                // decaf-hotspot's empty option arrays) holds nothing: it reaches nothing, and
                // must not saturate the walk as an unknown reference array would.
                if host_array::is_shared_empty(key) {
                    continue;
                }
                if let Some(data) = self.arrays.get(key) {
                    walk.extend(data.references());
                } else if host_array::class_of_key(key).starts_with("[L")
                    || host_array::class_of_key(key).starts_with("[[")
                {
                    // An opaque reference array has no known element snapshot.
                    walk.exhausted = true;
                }
                continue;
            }
            if !builders_only
                && (self.host_collection_kind(&value).is_some()
                    || self.host.holds_collection(&value)
                    || self.mutable_entry_reachable(&value))
                && !self.host.collection_contents_fixed(marker)
            {
                self.mark_collection_uncertain(&value);
                self.host.mark_host_collection_uncertain(marker);
            }
            if !builders_only && guava_multimap::source_for_value(self, &value).is_some() {
                guava_multimap::taint_operands(self, Some(&value), &[]);
            }
            // Follow backing handles instead of materializing a view. In
            // particular, a view over nCopies(Integer.MAX_VALUE, child) must
            // visit the one stored child, never allocate that many values.
            let array = self
                .host
                .array_view_of(marker)
                .map(|(array, _, _, _)| host_array::handle(array));
            let synchronized = self.host.synchronized_wrapped(&value);
            let set_from_map = self.host.set_from_map_source(&value);
            let sources = [
                self.host.unmodifiable_view_source(marker),
                self.host.view_copy_source(marker),
                self.host.reversed_view_source(marker),
                self.host
                    .sub_list_link(marker)
                    .map(|link| link.parent().to_owned()),
                self.host.map_entry_source(&value),
            ];
            let has_backing = array.is_some()
                || synchronized.is_some()
                || set_from_map.is_some()
                || sources.iter().any(Option::is_some);
            walk.extend(array.as_ref());
            walk.extend(synchronized.as_ref());
            walk.extend(set_from_map.as_ref());
            for source in sources.into_iter().flatten() {
                walk.push(&jar_object::stored_value(&source));
            }
            // Map rows contain both keys and values. Stop pushing at the bound,
            // including for a wide array/collection, not merely deep graphs.
            if !has_backing {
                if let Some((count, repeated)) = self.host.repeated_collection(&value) {
                    if count != 0 {
                        walk.push(&repeated);
                    }
                } else {
                    self.host
                        .reachable_host_edges(&value, true, &mut |child| walk.push(child));
                }
            }
            if has_backing || self.host.repeated_collection(&value).is_some() {
                self.host
                    .reachable_host_edges(&value, false, &mut |child| walk.push(child));
            }
            walk.extend(self.host.collection_comparator(marker).as_ref());
            if let Some((key, val)) = self.host.map_entry_parts(&value) {
                walk.push(&key);
                walk.push(&val);
            }
            walk.extend(self.host.unwrapped_view_entry(&value).as_ref());
            if let Some((first, second)) = self.dfu_pair_subclass_state(&value) {
                walk.push(&first);
                walk.push(&second);
            }

            // Instance fields, including inherited fields, are stored under the
            // allocation key. The same prefix covers model backing fields (e.g.
            // Guava multimap sources), without guessing their Java class layout.
            if let Some(key) = kotlin_stdlib::lazy_state_key(&value) {
                walk.extend(self.fields.get(&key));
                if let Some((_, initializer)) = kotlin_stdlib::lazy_parts(&value) {
                    walk.push(&initializer);
                }
            }
            walk.extend(self.fields.get(&format!("thread-local|{marker}")));
            let prefix = format!("{marker}|");
            for (_, child) in self
                .fields
                .range(prefix.clone()..)
                .take_while(|(key, _)| key.starts_with(&prefix))
            {
                if walk.push(child) {
                    break;
                }
            }
        }
        if builders_only {
            self.host.forget_callback_builder(None, None);
            return;
        }
        // A truncated walk proves nothing about unvisited objects. Saturate
        // the existing taint state rather than leaving their snapshots exact.
        self.heap_flags |= heap::HEAP_FLAG_UNCERTAIN_COLLECTION;
        self.fields.insert(ALL_UNCERTAIN.into(), Value::Int(1));
        self.host.mark_all_host_collections_uncertain();
        if let Some(host) = self.host.as_std_host_mut() {
            host.counted_call_reached_everything();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A counted call given a shared empty array (`<class>#empty`, as decaf-hotspot's file
    /// models pass empty option arrays) reaches nothing through it: the walk must not
    /// saturate, which would make every later array operand count (H6 review round 2).
    #[test]
    fn counted_call_with_shared_empty_array_does_not_saturate() {
        let call = MethodRef {
            owner: "java/nio/file/Files".into(),
            name: "isDirectory".into(),
            descriptor: "(Ljava/nio/file/Path;[Ljava/nio/file/LinkOption;)Z".into(),
        };
        let empty = Value::Host(HostRef::new(
            HostKind::UnknownArray,
            "[Ljava/nio/file/LinkOption;#empty",
        ));
        NativeJar::default()
            .with_persistent_runtime(&mut StdHost::new(), &[], |rt| {
                rt.taint_counted_reachable(
                    &call,
                    None,
                    &[Value::Ref(Some("config/a.txt".into())), empty],
                );
                assert!(!rt.fields.contains_key(ALL_UNCERTAIN));
                Ok(Value::Void)
            })
            .unwrap();
    }
}
