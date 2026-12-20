//! `Stream.iterator()` as JDK 25 runs it: the iterator pulls the pipeline one
//! source element at a time, as its `hasNext`/`next` ask for an element.
//!
//! `Stream.iterator()` is `Spliterators.iterator(spliterator())`. A pipeline
//! with stages hands out a `WrappingSpliterator`, which keeps a buffer: when
//! the iterator needs an element and the buffer is empty it asks the sink
//! chain whether it has been cancelled (a `limit` that is full) and, if not,
//! pushes the next source element through the stages into the buffer. An
//! element a stage drops (`filter`, `skip`) is pulled past; the elements one
//! source element makes (`flatMap`) all land in the buffer first. When the
//! source has no element left the stages' `end` runs once (`sorted` pushes its
//! sorted elements then), and the iterator is finished. So a lambda runs when
//! the iterator first needs the element it makes, not when `iterator()` is
//! called nor all at once:
//!
//! ```text
//! Stream.of(1, 2).peek(log).iterator();   // no log yet
//! it.hasNext();                           // log(1)
//! it.next(); it.hasNext();                // log(2)
//! ```
//!
//! This is the same sink chain the terminals push into (`stream_pipeline.rs`):
//! an iterator is a push opened with a buffer for its terminal
//! ([`Terminal::Collect`]) and a source cursor, advanced one element at a time
//! by [`Runtime::stream_iter_advance`] instead of in one loop.
//!
//! The adapter (`Spliterators$1Adapter`) answers `hasNext` from its one-element
//! lookahead (`valueReady`), `next` with a `NoSuchElementException` (no message)
//! when there is none, `remove` with `UnsupportedOperationException("remove")`
//! (`Iterator`'s default). Its `forEachRemaining` hands the elements to the
//! spliterator's own `forEachRemaining`: once a pull has run the stages that is
//! the same `hasNext`/`next` loop, before one it is not (below).
//!
//! **A stream over a host collection** (`ArrayList`, `HashSet`, ...) binds late,
//! at the first `hasNext`/`next`, and reads `modCount` as its spliterator does.
//! What the JDK reads when the collection changed between two pulls depends on
//! the collection's internals, so a change before a pull is counted, as is one
//! that left the contents other than a list's `set`; a structural change made
//! by a lambda during a pull throws `ConcurrentModificationException`, as the
//! spliterator's check after the element does.
//!
//! A stream with no stage over a value list that binds to no collection
//! (`Stream.of`, `List.of(..).stream()`) runs no lambda, so it keeps the
//! value-list model's iterator: the host's, which lives between runs.
//!
//! **Counted, not answered** (the call goes to the value-list model, which
//! counts a pipeline that runs code or binds to a host collection):
//!
//! * a parallel pipeline;
//! * a stream over a `Stream.concat` or a `StreamSupport.stream` spliterator
//!   (the JDK's `ConcatSpliterator` and jar spliterators are pulled in
//!   batches), or over a map view's copy;
//! * a primitive stream's iterator (`PrimitiveIterator`);
//! * `forEachRemaining` of an iterator that has not pulled yet, or that has no
//!   stage: the JDK pushes the whole pipeline into the action in one go (a
//!   `flatMap`'s or `sorted`'s upstream lambdas run before the action, an
//!   action that throws leaves the stream consumed) or runs the collection's
//!   bulk loop (its `modCount` is checked once, at the end);
//! * a `hasNext`/`next` after the stages ended with an exception (a `sorted`
//!   whose comparator threw): the JDK's sink still holds its elements;
//! * a `forEachRemaining` action that calls `hasNext`, `next` or
//!   `forEachRemaining` on the iterator it runs for (the JDK's loop shares the
//!   adapter's lookahead with it: the element such a call pulled never reaches
//!   the action);
//! * a `hasNext`/`next` after a stage threw part way through a push that had
//!   already buffered elements (a `flatMap`'s first elements): the JDK's next
//!   pull drops that partial buffer, or skips its first slot;
//! * an iterator called from inside one of its own stages' lambdas, or in a
//!   later run than the one that made it (the pull state is the run's);
//! * `getClass()`, `toString()` and `hashCode()` of the iterator.

use super::*;

/// Whether `value` is a `Stream.iterator()` handle.
pub(crate) fn is_handle(value: &Value) -> bool {
    matches!(value, Value::Host(handle) if handle.kind() == HostKind::StreamIterator)
}

/// The types a `Stream.iterator()` adapter surely is: `Spliterators$1Adapter`
/// implements `Iterator` and `Consumer` (JDK 25.0.5's reflection).
pub(crate) fn iterator_types(_: &str) -> &'static [&'static str] {
    &["java/util/Iterator", "java/util/function/Consumer"]
}

/// The source of an iterator once bound: its elements and the next to pull.
#[derive(Debug)]
struct Bound {
    values: Vec<Value>,
    next: usize,
    /// The host collection the source reads, and its `modCount` when the
    /// first pull bound it.
    origin: Option<OriginBound>,
    /// The marker of an array source: each pull reads its element from the
    /// array as it is then (`ArraySpliterator.tryAdvance`).
    array: Option<String>,
}

#[derive(Debug)]
struct OriginBound {
    origin: Origin,
    expected: crate::runtime::mod_count::ModStamp,
    /// Whether the collection keeps a `modCount` (`ArrayDeque` does not).
    tracked: bool,
}

/// One `Stream.iterator()` in flight.
#[derive(Debug)]
pub(super) struct StreamIter {
    /// The push (`Pipelines::drives`) holding its stages' state.
    drive: u64,
    /// The marker of the stream's source.
    marker: String,
    /// `None` until the first pull binds the source.
    bound: Option<Bound>,
    /// The elements the buffer holds, not yet handed out.
    pending: std::collections::VecDeque<Value>,
    /// `Adapter.nextElement` once `hasNext` has advanced (`valueReady`).
    ready: Option<Value>,
    /// The stages' `end` has run.
    finished: bool,
    /// The pipeline has stages (a `WrappingSpliterator`, not the source's own).
    staged: bool,
    /// A `sorted` (or what it pushed to) threw while the stages ended: the JDK's
    /// sink still holds what it buffered and a later pull sorts and pushes it
    /// again, which this model does not reproduce, so a later pull is counted.
    poisoned: bool,
    /// A `forEachRemaining` action is running: the JDK's loop is the
    /// spliterator's `tryAdvance` over the adapter, so a call the action makes
    /// on this iterator reads the same buffer the loop does (an element its
    /// `hasNext` pulled never reaches the action), which this model does not
    /// reproduce, so such a call is counted.
    in_action: bool,
}

/// A key no earlier iterator of this process had: the iterator table is a
/// run's, but its handle can outlive the run in a static field, and a later
/// run's own iterators must never answer to it. The process tag keeps a handle
/// from another process from resolving either.
fn next_key() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "r:{:016x}:{}",
        stream_tag(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn no_such_element() -> NativeError {
    NativeError::UncaughtException {
        class: "java/util/NoSuchElementException".into(),
        message: None,
        frame: None,
    }
}

impl<H: crate::runtime::Host> crate::runtime::Runtime<'_, H> {
    /// `Stream.iterator()` of `stream`, or `Ok(None)` for a stream this model
    /// does not pull (nothing is consumed then).
    pub(super) fn stream_iterator(&mut self, stream: &str) -> Result<Option<Value>, NativeError> {
        let Ok((Source::Values(marker), stages)) = self.chain(stream) else {
            return Ok(None);
        };
        if self.pipelines.parallel.contains(&marker)
            || self.pipelines.view_origins.contains_key(&marker)
        {
            return Ok(None);
        }
        // A bare value list (`Stream.of`, `List.of(..).stream()`) runs no
        // lambda and binds to no collection: nothing tells pulling from
        // handing out the list, which the host's iterator does (and holds
        // between runs).
        if stages.is_empty() && !self.pipelines.origins.contains_key(&marker) {
            return Ok(None);
        }
        self.consume(stream)?;
        let (_, drive) = self.open_drive(stream, Terminal::Collect(Vec::new()), None, true)?;
        let key = next_key();
        self.pipelines.iterators.insert(
            key.clone(),
            StreamIter {
                drive,
                marker,
                bound: None,
                pending: std::collections::VecDeque::new(),
                ready: None,
                finished: false,
                staged: !stages.is_empty(),
                poisoned: false,
                in_action: false,
            },
        );
        Ok(Some(Value::Host(HostRef::new(
            HostKind::StreamIterator,
            key,
        ))))
    }

    /// A call on a `Stream.iterator()` handle; `Ok(None)` for any other value
    /// or member.
    pub(super) fn stream_iterator_call(
        &mut self,
        r: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let Some(Value::Host(handle)) = receiver else {
            return Ok(None);
        };
        if handle.kind() != HostKind::StreamIterator {
            return Ok(None);
        }
        let key = handle.key().to_owned();
        if self
            .pipelines
            .iterators
            .get(&key)
            .is_some_and(|iterator| iterator.in_action)
            && matches!(r.name.as_str(), "hasNext" | "next" | "forEachRemaining")
        {
            return self.host.unknown_operand_call(r).map(Some);
        }
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("hasNext", "()Z") => match self.stream_iter_advance(&key)? {
                Some(more) => Ok(Some(Value::Int(i32::from(more)))),
                None => self.host.unknown_operand_call(r).map(Some),
            },
            ("next", "()Ljava/lang/Object;") => match self.stream_iter_next(&key)? {
                Some(value) => Ok(Some(value)),
                None => self.host.unknown_operand_call(r).map(Some),
            },
            // `Iterator.remove()`'s default.
            ("remove", "()V") => Err(NativeError::UncaughtException {
                class: "java/lang/UnsupportedOperationException".into(),
                message: Some("remove".into()),
                frame: None,
            }),
            // `Spliterators$1Adapter.forEachRemaining`: `requireNonNull`, then
            // the one-element lookahead, then the spliterator's own
            // `forEachRemaining`. An iterator whose stages already ran for a
            // pull (a `WrappingSpliterator` with its buffer) finishes as the
            // `hasNext`/`next` loop does. One never pulled hands the whole
            // pipeline to the action in one push (a `flatMap`'s or `sorted`'s
            // elements run their upstream lambdas first, an action that throws
            // leaves the source consumed), and a stage-less collection runs the
            // source's bulk loop (one `modCount` check, at the end): neither is
            // this loop, so those are counted.
            ("forEachRemaining", "(Ljava/util/function/Consumer;)V") => {
                let action = args.first().cloned().unwrap_or(Value::Ref(None));
                if action == Value::Ref(None) {
                    return Err(npe());
                }
                let loops = self.pipelines.iterators.get(&key).is_some_and(|iterator| {
                    iterator.staged && (iterator.bound.is_some() || iterator.finished)
                });
                if !loops {
                    return self.host.unknown_operand_call(r).map(Some);
                }
                loop {
                    match self.stream_iter_advance(&key)? {
                        Some(true) => {}
                        Some(false) => return Ok(Some(Value::Void)),
                        None => return self.host.unknown_operand_call(r).map(Some),
                    }
                    let Some(value) = self.stream_iter_next(&key)? else {
                        return self.host.unknown_operand_call(r).map(Some);
                    };
                    self.set_in_action(&key, true);
                    let done = self.call_sam("java/util/function/Consumer", &action, &[value]);
                    self.set_in_action(&key, false);
                    done?;
                }
            }
            _ => Ok(None),
        }
    }

    fn set_in_action(&mut self, key: &str, running: bool) {
        if let Some(iterator) = self.pipelines.iterators.get_mut(key) {
            iterator.in_action = running;
        }
    }

    /// `Adapter.next()`: the element `hasNext` advanced to, or a
    /// `NoSuchElementException`. `None`: the pull could not be modelled.
    fn stream_iter_next(&mut self, key: &str) -> Result<Option<Value>, NativeError> {
        match self.stream_iter_advance(key)? {
            Some(true) => Ok(self
                .pipelines
                .iterators
                .get_mut(key)
                .and_then(|iterator| iterator.ready.take())),
            Some(false) => Err(no_such_element()),
            None => Ok(None),
        }
    }

    /// `Adapter.hasNext()`: advance to the next element unless one is ready.
    /// `None`: a pull could not be modelled (counted by the caller).
    fn stream_iter_advance(&mut self, key: &str) -> Result<Option<bool>, NativeError> {
        // The iterator is out of the table while its lambdas run: a lambda
        // that calls it again finds none, and the call is counted.
        let Some(mut iterator) = self.pipelines.iterators.remove(key) else {
            return Ok(None);
        };
        let result = self.stream_iter_pull(&mut iterator);
        if matches!(result, Ok(Some(false))) {
            // Nothing more to pull: the stages' state is no longer needed.
            self.pipelines.drives.remove(&iterator.drive);
            iterator.bound = None;
        }
        self.pipelines.iterators.insert(key.to_owned(), iterator);
        result
    }

    /// `WrappingSpliterator.doAdvance` and `fillBuffer`.
    fn stream_iter_pull(&mut self, iterator: &mut StreamIter) -> Result<Option<bool>, NativeError> {
        if iterator.ready.is_some() {
            return Ok(Some(true));
        }
        if iterator.poisoned {
            return Ok(None);
        }
        loop {
            // The buffer's elements go out one at a time, and the buffer is
            // refilled only once empty.
            if let Some(value) = iterator.pending.pop_front() {
                iterator.ready = Some(value);
                return Ok(Some(true));
            }
            if iterator.finished {
                return Ok(Some(false));
            }
            if iterator.bound.is_none() {
                let Some(bound) = self.stream_iter_bind(&iterator.marker)? else {
                    return Ok(None);
                };
                iterator.bound = Some(bound);
            }
            let exhausted = iterator
                .bound
                .as_ref()
                .is_none_or(|bound| bound.next >= bound.values.len());
            if exhausted || self.cancelled(iterator.drive, 0) {
                // `bufferSink.end()`: a `sorted` pushes its elements now.
                if let Err(error) = self.flush(iterator.drive, 0) {
                    iterator.poisoned = true;
                    return Err(error);
                }
                iterator.finished = true;
            } else {
                let Some(bound) = iterator.bound.as_mut() else {
                    return Ok(None);
                };
                let Some(value) = self.stream_iter_element(bound)? else {
                    return Ok(None);
                };
                if let Err(error) = self.accept(iterator.drive, 0, value) {
                    // A stage threw part way through the push: what the push
                    // had already put in the buffer stays there for the JDK
                    // too, but its next pull drops it (and skips its first
                    // slot when the throw came on the first pull), which this
                    // model does not reproduce, so a later pull is counted.
                    if self.stream_iter_buffered(iterator.drive) {
                        iterator.poisoned = true;
                    }
                    return Err(error);
                }
                match self.stream_iter_unchanged(iterator) {
                    Ok(true) => {}
                    Ok(false) => return Ok(None),
                    Err(error) => {
                        // The spliterator's `modCount` check threw after
                        // `accept` pushed into the buffer: the same partial
                        // push as a stage's throw, whose next pull drops it.
                        if self.stream_iter_buffered(iterator.drive) {
                            iterator.poisoned = true;
                        }
                        return Err(error);
                    }
                }
            }
            if let Some(Terminal::Collect(buffer)) = self
                .pipelines
                .drives
                .get_mut(&iterator.drive)
                .map(|drive| &mut drive.terminal)
            {
                iterator.pending.extend(std::mem::take(buffer));
            }
        }
    }

    /// Whether the drive's buffer holds elements no pull has taken yet.
    fn stream_iter_buffered(&self, drive: u64) -> bool {
        matches!(
            self.pipelines.drives.get(&drive).map(|drive| &drive.terminal),
            Some(Terminal::Collect(buffer)) if !buffer.is_empty()
        )
    }

    /// The source's elements at the first pull: a host collection is read
    /// now, as its spliterator binds late.
    fn stream_iter_bind(&mut self, marker: &str) -> Result<Option<Bound>, NativeError> {
        use crate::runtime::mod_count::ModVerdict;
        let origin = self.pipelines.origins.get(marker).cloned();
        let array = self
            .pipelines
            .arrays
            .contains_key(marker)
            .then(|| marker.to_owned());
        if array.is_some() {
            self.bind_sources(marker)?;
        }
        let mut bound_origin = None;
        if let Some(origin) = origin {
            self.bind_sources(marker)?;
            if let Some(expected) = origin.sub_list_expected {
                // A linked sub-list's `spliterator()` read the parent's
                // `modCount` when `stream()` was called.
                match self.capture_mod_count(&origin.collection).verdict(expected) {
                    ModVerdict::Same => {}
                    ModVerdict::Changed => return Err(concurrent_modification()),
                    ModVerdict::Unknown => return Ok(None),
                }
            }
            let expected = origin
                .sub_list_expected
                .unwrap_or_else(|| self.capture_mod_count(&origin.collection));
            let tracked = self.has_mod_count(&origin.collection);
            bound_origin = Some(OriginBound {
                origin,
                expected,
                tracked,
            });
        }
        let values = self
            .streams
            .get(marker)
            .map(|entry| entry.values.clone())
            .unwrap_or_default();
        Ok(Some(Bound {
            values,
            next: 0,
            origin: bound_origin,
            array,
        }))
    }

    /// The next source element to push, read as the source's spliterator
    /// reads it. `None`: the collection changed since it was bound in a way
    /// whose reading is not modelled.
    fn stream_iter_element(&mut self, bound: &mut Bound) -> Result<Option<Value>, NativeError> {
        use crate::runtime::mod_count::ModVerdict;
        let index = bound.next;
        let mut value = bound.values[index].clone();
        if let Some(marker) = &bound.array {
            value = self.array_source_element(marker, index)?.unwrap_or(value);
        }
        bound.next += 1;
        let Some(source) = &bound.origin else {
            return Ok(Some(value));
        };
        let now = self.origin_items(&source.origin)?;
        let verdict = if source.tracked {
            self.capture_mod_count(&source.origin.collection)
                .verdict(source.expected)
        } else if crate::runtime::same_items(&now, &bound.values) {
            ModVerdict::Same
        } else {
            ModVerdict::Unknown
        };
        if verdict != ModVerdict::Same {
            return Ok(None);
        }
        // A list's spliterator reads each element from the live list, so a
        // `set` made since is seen; any other collection's contents may not
        // change without its `modCount` doing so.
        if APPEND_SAFE.contains(&source.origin.class.as_str()) {
            return Ok(Some(now.get(index).cloned().unwrap_or(value)));
        }
        if now != bound.values {
            return Ok(None);
        }
        Ok(Some(value))
    }

    /// The spliterator's check right after `accept`: a structural change made
    /// by a lambda throws; `false` when a change cannot be told from none.
    fn stream_iter_unchanged(&mut self, iterator: &StreamIter) -> Result<bool, NativeError> {
        use crate::runtime::mod_count::ModVerdict;
        let Some(bound) = &iterator.bound else {
            return Ok(true);
        };
        let Some(source) = &bound.origin else {
            return Ok(true);
        };
        let now = self.origin_items(&source.origin)?;
        let verdict = if source.tracked {
            self.capture_mod_count(&source.origin.collection)
                .verdict(source.expected)
        } else if crate::runtime::same_items(&now, &bound.values) {
            ModVerdict::Same
        } else {
            ModVerdict::Unknown
        };
        match verdict {
            ModVerdict::Changed => Err(concurrent_modification()),
            ModVerdict::Unknown => Ok(false),
            ModVerdict::Same => {
                Ok(now == bound.values || APPEND_SAFE.contains(&source.origin.class.as_str()))
            }
        }
    }
}
