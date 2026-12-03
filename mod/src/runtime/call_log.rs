//! Lossless host-call history. A common call (including its exact operands) can
//! occupy many positions in the log. Share those immutable rows across positions
//! and host snapshots. Only the public slice accessors need a contiguous copy.

use super::{Boxed, HostInvocation, MethodRef, Value};
use crate::runtime::fx_hash::{FxHashMap, FxHasher};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

// Exclusive logical end, so a rewind or a slice read can find its first run
// by binary search. Immutable values are shared by nonadjacent runs too.
#[derive(Clone)]
struct Run<T> {
    end: usize,
    // Number of unretained diagnostic calls before this run.
    skipped: usize,
    row: Arc<T>,
    // The row's hash, so a repeated call can answer it without hashing again.
    hash: u64,
}

pub(crate) struct Log<T> {
    runs: Arc<Vec<Run<T>>>,
    skipped: usize,
    // A bounded lookup accelerator, never another owner of a recorded value.
    recent: FxHashMap<u64, usize>,
    slice: OnceLock<Vec<T>>,
    // Reuse the prefix of the last slice when another read needs the new
    // tail. Reading once must not turn on deep copying for all future calls.
    prefix: Mutex<Vec<T>>,
}

impl<T> Default for Log<T> {
    fn default() -> Self {
        Self {
            runs: Arc::default(),
            skipped: 0,
            recent: FxHashMap::default(),
            slice: OnceLock::new(),
            prefix: Mutex::default(),
        }
    }
}

impl<T> Clone for Log<T> {
    fn clone(&self) -> Self {
        Self {
            runs: Arc::clone(&self.runs),
            skipped: self.skipped,
            ..Self::default()
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for Log<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T> Log<T> {
    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.indexed().map(|(_, row)| row)
    }

    pub(super) fn indexed(&self) -> impl DoubleEndedIterator<Item = (usize, &T)> {
        self.runs.iter().enumerate().flat_map(|(index, run)| {
            let start = index.checked_sub(1).map_or(0, |i| self.runs[i].end);
            (start + run.skipped..run.end + run.skipped).map(move |index| (index, run.row.as_ref()))
        })
    }

    pub(super) fn skip(&mut self) {
        self.skipped += 1;
    }

    /// Heap tracing cares only whether a value is reachable.
    pub(super) fn run_values(&self) -> impl Iterator<Item = &T> {
        self.runs.iter().map(|run| run.row.as_ref())
    }

    pub(super) fn len(&self) -> usize {
        self.runs.last().map_or(0, |run| run.end) + self.skipped
    }
}

impl<T: Clone> Log<T> {
    pub(super) fn truncate(&mut self, len: usize) {
        if len >= self.len() {
            return;
        }
        let runs = Arc::make_mut(&mut self.runs);
        let whole = runs.partition_point(|run| run.end + run.skipped <= len);
        let mut retained = whole.checked_sub(1).map_or(0, |index| runs[index].end);
        let partial = runs
            .get(whole)
            .is_some_and(|run| retained + run.skipped < len);
        runs.truncate(whole + usize::from(partial));
        if partial {
            let last = runs.last_mut().unwrap();
            retained = len - last.skipped;
            last.end = retained;
        }
        self.skipped = len - retained;
        self.recent.clear();
        if let Some(slice) = self.slice.get_mut() {
            slice.truncate(retained);
        } else {
            self.prefix.get_mut().unwrap().truncate(retained);
        }
    }

    pub(super) fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        let mut previous = 0;
        let mut end = 0;
        Arc::make_mut(&mut self.runs).retain_mut(|run| {
            let count = run.end - previous;
            previous = run.end;
            if keep(&run.row) {
                end += count;
                run.end = end;
                true
            } else {
                false
            }
        });
        self.recent.clear();
        self.slice.take();
        self.prefix.get_mut().unwrap().clear();
    }

    pub(super) fn as_slice(&self) -> &[T] {
        self.slice.get_or_init(|| {
            let mut prefix = std::mem::take(&mut *self.prefix.lock().unwrap());
            let first = self.runs.partition_point(|run| run.end <= prefix.len());
            prefix.reserve(self.len() - self.skipped - prefix.len());
            for run in &self.runs[first..] {
                prefix.resize(run.end, (*run.row).clone());
            }
            prefix
        })
    }

    /// Record one more occurrence of a row, extending the previous run when it is
    /// the same row. The hash is computed only when a new run is needed, so a call
    /// that repeats the previous one hashes nothing. Returns the row's hash.
    fn append(
        &mut self,
        hash: impl FnOnce() -> u64,
        same: impl Fn(&T) -> bool,
        make: impl FnOnce() -> T,
    ) -> u64 {
        if let Some(slice) = self.slice.take() {
            *self.prefix.get_mut().unwrap() = slice;
        }
        let runs = Arc::make_mut(&mut self.runs);
        if let Some(last) = runs.last_mut()
            && last.skipped == self.skipped
            && same(&last.row)
        {
            last.end += 1;
            return last.hash;
        }
        let hash = hash();
        let row = match self.recent.get(&hash).map(|&index| &runs[index].row) {
            Some(row) if same(row) => Arc::clone(row),
            _ => {
                if self.recent.len() == 4096 {
                    self.recent.clear();
                }
                self.recent.insert(hash, runs.len());
                Arc::new(make())
            }
        };
        let end = runs.last().map_or(1, |run| run.end + 1);
        runs.push(Run {
            end,
            skipped: self.skipped,
            row,
            hash,
        });
        hash
    }
}

// Value::eq implements Java value equality. History must also preserve boxing,
// raw floating-point payloads and the identity of noncanonical host handles.
// A handle's origin is shared only by clones of that exact construction.
#[derive(PartialEq, Eq, Hash)]
enum Operand<'a> {
    Int(i32),
    Long(i64),
    Float(u64),
    Ref(Option<&'a str>),
    Boxed(Boxed),
    Host(u64),
    Void,
}

fn operand(value: &Value) -> Operand<'_> {
    match value {
        Value::Int(n) => Operand::Int(*n),
        Value::Long(n) => Operand::Long(*n),
        Value::Float(n) => Operand::Float(n.to_bits()),
        Value::Ref(text) => Operand::Ref(text.as_deref()),
        Value::Boxed(b) => Operand::Boxed(*b),
        Value::Host(handle) => Operand::Host(handle.origin()),
        Value::Void => Operand::Void,
    }
}

/// In counting mode, preserve the last real method for collection diagnostics,
/// including across rewinds. One ID per distinct signature, never per operand.
#[derive(Clone, Debug, Default)]
pub(super) struct MethodContext {
    ids: FxHashMap<Arc<MethodRef>, usize>,
    methods: Vec<Arc<MethodRef>>,
    pub last: Option<usize>,
}

impl MethodContext {
    pub fn method(&self) -> Option<&MethodRef> {
        self.methods.get(self.last?).map(Arc::as_ref)
    }

    pub fn note(&mut self, method: &MethodRef) {
        if self.method() == Some(method) {
            return;
        }
        self.last = Some(match self.ids.get(method) {
            Some(&id) => id,
            None => {
                let id = self.methods.len();
                let key = Arc::new(method.clone());
                self.ids.insert(Arc::clone(&key), id);
                self.methods.push(key);
                id
            }
        });
    }
}

impl Log<MethodRef> {
    pub(super) fn record(&mut self, method: &MethodRef) -> u64 {
        self.append(
            || {
                let mut hash = FxHasher::default();
                method.hash(&mut hash);
                hash.finish()
            },
            |row| row == method,
            || method.clone(),
        )
    }
}

impl Log<HostInvocation> {
    pub(super) fn record(
        &mut self,
        method_hash: u64,
        method: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) {
        // Hashed before the run check: a receiver compared before it is hashed
        // costs this log more than the hash saves (measured on the registry model).
        let mut hash = FxHasher::default();
        method_hash.hash(&mut hash);
        receiver.map(operand).hash(&mut hash);
        for arg in args {
            operand(arg).hash(&mut hash);
        }
        let hash = hash.finish();
        self.append(
            || hash,
            |row| {
                row.method == *method
                    && row.receiver.as_ref().map(operand) == receiver.map(operand)
                    && row.args.iter().map(operand).eq(args.iter().map(operand))
            },
            || HostInvocation {
                method: method.clone(),
                receiver: receiver.cloned(),
                args: args.to_vec(),
            },
        );
    }
}

impl Log<Value> {
    pub(super) fn record_value(&mut self, value: &Value) {
        let mut hash = FxHasher::default();
        operand(value).hash(&mut hash);
        let hash = hash.finish();
        self.append(
            || hash,
            |row| operand(row) == operand(value),
            || value.clone(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{HostKind, HostRef};

    #[test]
    fn sparse_log_keeps_registration_ordinals_through_retain_and_rewind() {
        let mut log = Log::<Value>::default();
        for value in [Some(1), None, Some(1), Some(1), None, Some(2), None] {
            match value {
                Some(n) => log.record_value(&Value::Int(n)),
                None => log.skip(),
            }
        }
        assert_eq!(log.len(), 7);
        assert_eq!(
            log.as_slice(),
            &[Value::Int(1), Value::Int(1), Value::Int(1), Value::Int(2)]
        );
        let snapshot = log.clone();
        log.retain(|row| *row != Value::Int(2));
        assert_eq!(log.len(), 6);
        for len in (0..=6).rev() {
            log.truncate(len);
            let indices: Vec<_> = log.indexed().map(|(index, _)| index).collect();
            assert_eq!(
                indices,
                [0, 2, 3]
                    .into_iter()
                    .filter(|i| *i < len)
                    .collect::<Vec<_>>()
            );
            assert_eq!(log.as_slice().len(), indices.len());
        }
        assert_eq!(
            snapshot.indexed().map(|(i, _)| i).collect::<Vec<_>>(),
            [0, 2, 3, 5]
        );
    }

    #[test]
    fn sharing_preserves_operand_bits_origins_and_snapshot_order() {
        let method = MethodRef {
            owner: "demo/Probe".into(),
            name: "accept".into(),
            descriptor: "(Ljava/lang/Object;)V".into(),
        };
        let handle = || Value::Host(HostRef::new(HostKind::JarObject, "demo/Probe#1"));
        let values = [
            Value::Int(42),
            Value::Boxed(Boxed::Integer(42)),
            Value::Float(f64::from_bits(0x7ff8000000000001)),
            Value::Float(f64::from_bits(0x7ff8000000000002)),
            handle(),
            handle(),
        ];
        let mut log = Log::<HostInvocation>::default();
        for value in values.iter().chain(&values) {
            log.record(0, &method, None, std::slice::from_ref(value));
        }
        let snapshot = log.clone();
        let exact = |row: &HostInvocation, value: &Value| operand(&row.args[0]) == operand(value);
        assert!(
            log.as_slice()
                .iter()
                .zip(values.iter().cycle())
                .all(|(row, value)| exact(row, value))
        );
        log.truncate(1);
        log.record(0, &method, None, &values[1..2]);
        assert_eq!(log.as_slice().len(), 2);
        assert!(exact(&log.as_slice()[1], &values[1]));
        assert_eq!(snapshot.len(), 2 * values.len());
        assert!(exact(
            snapshot.iter().next_back().unwrap(),
            values.last().unwrap()
        ));
    }
}
