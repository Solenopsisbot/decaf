//! Lossless host-call history. A common call (including its exact operands) can
//! occupy many positions in the log. Share those immutable rows across positions
//! and host snapshots. Only the public slice accessors need a contiguous copy.

use super::{Boxed, HostInvocation, MethodRef, Value};
use crate::runtime::fx_hash::{FxHashMap, FxHasher};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) struct Log<T> {
    rows: Arc<Vec<Arc<T>>>,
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
            rows: Arc::default(),
            recent: FxHashMap::default(),
            slice: OnceLock::new(),
            prefix: Mutex::default(),
        }
    }
}

impl<T> Clone for Log<T> {
    fn clone(&self) -> Self {
        Self {
            rows: Arc::clone(&self.rows),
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
    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + ExactSizeIterator {
        self.rows.iter().map(Arc::as_ref)
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn truncate(&mut self, len: usize) {
        if len < self.len() {
            Arc::make_mut(&mut self.rows).truncate(len);
            self.recent.clear();
            if let Some(slice) = self.slice.get_mut() {
                slice.truncate(len);
            } else {
                self.prefix.get_mut().unwrap().truncate(len);
            }
        }
    }

    pub(super) fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        Arc::make_mut(&mut self.rows).retain(|row| keep(row));
        self.recent.clear();
        self.slice.take();
        self.prefix.get_mut().unwrap().clear();
    }
}

impl<T: Clone> Log<T> {
    pub(super) fn as_slice(&self) -> &[T] {
        self.slice.get_or_init(|| {
            let mut prefix = std::mem::take(&mut *self.prefix.lock().unwrap());
            prefix.extend(self.rows[prefix.len()..].iter().map(|row| (**row).clone()));
            prefix
        })
    }

    fn append(&mut self, hash: u64, same: impl Fn(&T) -> bool, make: impl FnOnce() -> T) {
        let row = match self.recent.get(&hash).map(|&index| &self.rows[index]) {
            Some(row) if same(row) => Arc::clone(row),
            _ => {
                if self.recent.len() == 4096 {
                    self.recent.clear();
                }
                self.recent.insert(hash, self.rows.len());
                Arc::new(make())
            }
        };
        if let Some(slice) = self.slice.take() {
            *self.prefix.get_mut().unwrap() = slice;
        }
        Arc::make_mut(&mut self.rows).push(row);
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

impl Log<MethodRef> {
    pub(super) fn record(&mut self, method: &MethodRef) -> u64 {
        let mut hash = FxHasher::default();
        method.hash(&mut hash);
        let hash = hash.finish();
        self.append(hash, |row| row == method, || method.clone());
        hash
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
        let mut hash = FxHasher::default();
        method_hash.hash(&mut hash);
        receiver.map(operand).hash(&mut hash);
        for arg in args {
            operand(arg).hash(&mut hash);
        }
        self.append(
            hash.finish(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{HostKind, HostRef};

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
