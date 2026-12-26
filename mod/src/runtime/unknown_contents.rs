//! Lists a counted copy constructor built (`new ArrayList<>(unknown)`), whose
//! contents no model knows (#745).
//!
//! Such a list has no collection row: handing it around, storing it and
//! comparing it by identity are exact and are not counted. A call that needs
//! its elements refuses naming the call that produced them; `clear()` gives it
//! the exact empty row.

use super::*;

impl StdHost {
    /// The unknown list `marker` reads, through any views over it, and the call
    /// that produced its contents.
    pub(crate) fn unknown_contents_root(&self, marker: &str) -> Option<(String, MethodRef)> {
        if self.unknown_contents.is_empty() {
            return None;
        }
        let mut marker = marker.to_owned();
        // As `collection_contents`: each hop follows one row of a view table.
        let hops_bound = self.unmodifiable_collections.len()
            + self.synchronized_views.len()
            + self.reversed_views.len()
            + 1;
        for _ in 0..hops_bound {
            let target = self.synchronized_target(&marker).to_owned();
            if let Some(call) = self.unknown_contents.get(&target) {
                return Some((target, call.clone()));
            }
            marker = if let Some(Some(source)) = self.unmodifiable_collections.get(&target) {
                source.clone()
            } else if let Some((base, _)) = self.reversed_views.get(&target) {
                base.clone()
            } else {
                Host::view_copy_source(self, &target)?
            };
        }
        None
    }

    pub(crate) fn clear_unknown_contents(&mut self, marker: &str) {
        let Some((target, _)) = self.unknown_contents_root(marker) else {
            return;
        };
        self.unknown_contents.remove(&target);
        let class = jar_object::collection_class(&target);
        let vector = class == "java/util/Vector";
        let sized = vector || class == "java/util/ArrayList";
        self.mutable_collections.entry(target.clone()).or_default();
        if sized {
            self.mutable_collections.set_capacity(target, 0, vector);
        }
    }
}

/// Why `value` could not be read as a collection.
pub(crate) fn unreadable<H: Host + ?Sized>(host: &H, value: &Value) -> NativeError {
    match jar_object::object_key(value).and_then(|key| host.unknown_contents(key)) {
        Some(call) => NativeError::UnknownValueUsed { call },
        None => not_a_collection(value),
    }
}

impl<H: Host> Runtime<'_, H> {
    pub(crate) fn unknown_contents_of(&self, value: &Value) -> Option<MethodRef> {
        if !self.host.has_unknown_contents() {
            return None;
        }
        self.host.unknown_contents(jar_object::object_key(value)?)
    }

    fn is_unmodifiable_view(&self, value: &Value) -> bool {
        matches!(
            self.host_collection_class(value).as_deref(),
            Some(
                "java/util/Collections$UnmodifiableCollection"
                    | "java/util/Collections$UnmodifiableList"
                    | "java/util/Collections$UnmodifiableRandomAccessList"
            )
        )
    }

    fn is_list_value(&self, value: &Value) -> bool {
        is_unknown_value(value)
            || self.host_collection_kind(value) == Some(object_methods::CollectionKind::List)
            || self.value_instance_of(value, "java/util/List")
    }

    /// `a.equals(b)` where one side holds unknown contents. A list equals
    /// itself and nothing that is no `List`; against another list the answer
    /// needs the contents. `None` leaves the pair to the ordinary rules.
    pub(crate) fn unknown_contents_equals(
        &self,
        a: &Value,
        b: &Value,
    ) -> Result<Option<bool>, NativeError> {
        if !self.host.has_unknown_contents() || *a == Value::Ref(None) {
            return Ok(None);
        }
        let (call, other) = match (self.unknown_contents_of(a), self.unknown_contents_of(b)) {
            (Some(call), _) => (call, b),
            (None, Some(call)) => (call, a),
            (None, None) => return Ok(None),
        };
        if object_methods::identical(a, b) {
            return Ok(Some(true));
        }
        if self.is_list_value(other) {
            return Err(NativeError::UnknownValueUsed { call });
        }
        // A jar object's own `equals` runs; any read it makes refuses.
        Ok(match self.jar_object_class(a) {
            Some(_) => None,
            None => Some(false),
        })
    }

    /// A list member called on a list of unknown contents, directly, through
    /// a view or through a method reference. `Some` is the exact answer;
    /// `None` lets the ordinary dispatch run it.
    #[inline(never)]
    #[cold]
    pub(crate) fn unknown_contents_member(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(call) = self.unknown_contents_of(receiver) else {
            return Ok(None);
        };
        let Some(key) = jar_object::object_key(receiver) else {
            return Ok(None);
        };
        let refuse = Err(NativeError::UnknownValueUsed { call });
        // An unmodifiable view throws whatever it holds.
        if self.is_unmodifiable_view(receiver)
            && matches!(
                r.name.as_str(),
                "add"
                    | "addAll"
                    | "addFirst"
                    | "addLast"
                    | "set"
                    | "remove"
                    | "removeAll"
                    | "retainAll"
                    | "removeIf"
                    | "replaceAll"
                    | "sort"
                    | "clear"
            )
        {
            return Ok(None);
        }
        let answer = match (r.name.as_str(), r.descriptor.as_str(), args) {
            // Making a reversed view reads nothing.
            ("getClass", _, _) | ("reversed", _, _) => return Ok(None),
            ("clear", "()V", _) => {
                self.host.clear_unknown_contents_of(key);
                return Ok(None);
            }
            ("equals", "(Ljava/lang/Object;)Z", [other]) => {
                if object_methods::identical(receiver, other) {
                    Value::Int(1)
                } else if self.is_list_value(other) {
                    return refuse;
                } else {
                    Value::Int(0)
                }
            }
            // An append at an end reads nothing and leaves the contents unknown.
            ("add" | "offer" | "offerFirst" | "offerLast", "(Ljava/lang/Object;)Z", _) => {
                Value::Int(1)
            }
            (
                "add" | "addFirst" | "addLast" | "push" | "addElement",
                "(Ljava/lang/Object;)V",
                _,
            )
            | ("add", "(ILjava/lang/Object;)V", [Value::Int(0), _]) => Value::Void,
            ("addAll", "(Ljava/util/Collection;)Z", [source])
            | ("addAll", "(ILjava/util/Collection;)Z", [Value::Int(0), source]) => {
                let elements = runtime_collection_values(self.host, source)?;
                Value::Int(i32::from(!elements.is_empty()))
            }
            ("removeAll" | "containsAll", "(Ljava/util/Collection;)Z", [source]) => {
                if !runtime_collection_values(self.host, source)?.is_empty() {
                    return refuse;
                }
                Value::Int(i32::from(r.name == "containsAll"))
            }
            _ => return refuse,
        };
        if r.name.starts_with("add") || r.name.starts_with("offer") || r.name == "push" {
            self.host.note_unknown_append(key);
        }
        Ok(Some(answer))
    }

    /// The constructors and static methods that handle unknown list contents
    /// without reading them.
    #[inline(never)]
    #[cold]
    pub(crate) fn unknown_contents_static(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(call) = args
            .first()
            .and_then(|first| self.unknown_contents_of(first))
        else {
            return Ok(None);
        };
        if r.name == "<init>"
            && r.descriptor == "(Ljava/util/Collection;)V"
            && is_list_owner(&r.owner)
        {
            // A copy of an unknown list holds the same unknown contents.
            let Some(key) = receiver.and_then(jar_object::object_key) else {
                return Ok(None);
            };
            self.host.hold_unknown_contents(key, call);
            return Ok(Some(Value::Void));
        }
        if r.owner == "java/util/Collections"
            && r.name == "addAll"
            && let Some(array) = args.get(1).and_then(crate::runtime::host_array::array_key)
            && let Some(data) = self.arrays.get(array)
            && let Some(key) = args.first().and_then(jar_object::object_key)
        {
            let added = !data.references().is_empty();
            if added && self.is_unmodifiable_view(&args[0]) {
                return Err(NativeError::UncaughtException {
                    class: "java/lang/UnsupportedOperationException".into(),
                    message: None,
                    frame: None,
                });
            }
            self.host.note_unknown_append(key);
            return Ok(Some(Value::Int(i32::from(added))));
        }
        Ok(None)
    }
}
