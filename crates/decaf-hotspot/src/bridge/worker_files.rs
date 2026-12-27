//! File ordering lives under STATE, alongside the model. A terminated reader
//! remains unordered until dispatch imports its completion, possibly transitively.
use super::{ExecContextId, State, current_exec_context, off_dispatch_origin};
use horizon_native_java::{Host, MethodRef, OperandTier};
use std::collections::{BTreeSet, HashMap, HashSet};

const DISPATCH: ExecContextId = ExecContextId::Thread(0);

#[derive(Default)]
pub(super) struct FileOrder {
    sequence: u64,
    writes: HashMap<String, u64>,
    starts: HashMap<ExecContextId, u64>,
    readers: HashMap<ExecContextId, (Vec<String>, BTreeSet<String>)>,
    imports: HashMap<ExecContextId, HashSet<ExecContextId>>,
    conflicts: HashSet<(ExecContextId, String)>,
}

// Include directory listings and ancestor changes, but not sibling paths.
fn overlaps(a: &str, b: &str) -> bool {
    let a = std::path::Path::new(a);
    let b = std::path::Path::new(b);
    a.starts_with(b) || b.starts_with(a)
}

impl State {
    pub(crate) fn file_edge(&mut self, id: ExecContextId, observed: bool) {
        let order = &mut self.file_order;
        if !observed {
            order.starts.insert(id, order.sequence);
            return;
        }
        let observer = current_exec_context();
        let mut imports = order.imports.get(&id).cloned().unwrap_or_default();
        imports.insert(id);
        if observer == DISPATCH {
            for key in imports {
                order.readers.remove(&key);
            }
        } else {
            order.imports.entry(observer).or_default().extend(imports);
        }
    }

    /// Called after computing the real answer, before releasing STATE or
    /// marshalling it. An E2 conflict must not change that read's own result.
    pub(crate) fn file_access(&mut self, paths: Vec<String>, write: bool) {
        let id = current_exec_context();
        let order = &mut self.file_order;
        if id == DISPATCH && !write {
            return;
        }
        if id != DISPATCH && (write || paths.is_empty()) {
            let mods = off_dispatch_origin().expect("worker context").1;
            self.model_context().taint_session_files(&paths);
            self.file_conflict(mods, "worker file mutation".into());
            return;
        }
        let mut conflicts = Vec::new();
        if write {
            order.sequence += 1;
            for path in paths {
                for (&reader, (mods, reads)) in &order.readers {
                    for read in reads {
                        if overlaps(read, &path) && order.conflicts.insert((reader, read.clone())) {
                            conflicts.push((mods.clone(), read.clone()));
                        }
                    }
                }
                order.writes.insert(path, order.sequence);
            }
        } else {
            let start = order.starts.get(&id).copied().unwrap_or(0);
            let (mods, reads) = order.readers.entry(id).or_insert_with(|| {
                (
                    off_dispatch_origin().expect("worker context").1,
                    BTreeSet::new(),
                )
            });
            for path in paths {
                if order
                    .writes
                    .iter()
                    .any(|(p, &seq)| seq > start && overlaps(p, &path))
                    && order.conflicts.insert((id, path.clone()))
                {
                    conflicts.push((mods.clone(), path.clone()));
                }
                reads.insert(path);
            }
        }
        for (mods, path) in conflicts {
            self.model_context()
                .taint_session_files(std::slice::from_ref(&path));
            self.file_conflict(mods, format!("concurrent file access ({path})"));
        }
    }

    fn file_conflict(&mut self, mods: Vec<String>, reason: String) {
        let call = MethodRef {
            owner: "hotspot".into(),
            name: format!("{reason} ({})", mods.join(",")),
            descriptor: "()V".into(),
        };
        let _ = self.host().unknown_operand_call(&call);
        self.model_context()
            .note_counted_call(&call, OperandTier::Other);
        let key = format!("hotspot#{}()V", call.name);
        let mut ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
        *ledger.off_thread_counts.entry((mods, key)).or_default() += 1;
    }
}
