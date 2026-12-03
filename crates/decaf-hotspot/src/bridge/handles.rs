//! Java owns reachability and slot reuse. Each populated slot belongs to one
//! generation. Rust holds the Decaf value and no strong Java reference.

use horizon_native_java::{HostKind, HostRef, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Handles {
    slots: Vec<Option<(i64, Value)>>,
    hosts: HashMap<Identity, i64>,
    text: HashMap<String, i64>,
}

#[derive(PartialEq, Eq, Hash)]
enum Identity {
    Key(HostRef),
    Origin(HostKind, u64),
}

impl From<&HostRef> for Identity {
    fn from(handle: &HostRef) -> Self {
        if !handle.canonical()
            && matches!(
                handle.kind(),
                HostKind::Identifier | HostKind::Optional | HostKind::Path
            )
        {
            Self::Origin(handle.kind(), handle.origin())
        } else {
            // On other handles the semantic key may name a singleton or an
            // unknown alias. Materialization checks that identity is known.
            Self::Key(handle.clone())
        }
    }
}

impl Handles {
    pub(super) fn get(&self, id: i64) -> Option<&Value> {
        let (live, value) = self.slots.get(id as u32 as usize)?.as_ref()?;
        (*live == id).then_some(value)
    }

    pub(super) fn id(&self, value: &Value) -> Option<i64> {
        match value {
            Value::Host(handle) => self.hosts.get(&handle.into()).copied(),
            Value::Ref(Some(text)) => self.text.get(text).copied(),
            _ => None,
        }
    }

    pub(super) fn insert(&mut self, id: i64, value: Value) -> Option<Value> {
        let slot = id as u32 as usize;
        if slot >= self.slots.len() {
            self.slots.resize_with(slot + 1, || None);
        }
        let retired = self.slots[slot].as_ref().map(|(id, _)| *id);
        let previous = retired.and_then(|id| self.remove(id));
        match &value {
            Value::Host(handle) => {
                self.hosts.insert(handle.into(), id);
            }
            Value::Ref(Some(text)) => {
                self.text.insert(text.clone(), id);
            }
            _ => {}
        }
        self.slots[slot] = Some((id, value));
        previous
    }

    pub(super) fn remove(&mut self, id: i64) -> Option<Value> {
        let slot = self.slots.get_mut(id as u32 as usize)?;
        if !matches!(slot, Some((live, _)) if *live == id) {
            return None;
        }
        let (_, value) = slot.take()?;
        match &value {
            Value::Host(handle) => {
                let identity = Identity::from(handle);
                if self.hosts.get(&identity) == Some(&id) {
                    self.hosts.remove(&identity);
                }
            }
            Value::Ref(Some(text)) if self.text.get(text) == Some(&id) => {
                self.text.remove(text);
            }
            _ => {}
        }
        Some(value)
    }
}
