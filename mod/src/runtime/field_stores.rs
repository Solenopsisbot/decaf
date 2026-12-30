//! Which game fields some mod class may store.
//!
//! `mutable` in a class tweaker takes `final` off a field for every class of the launch, so
//! whatever says that a field keeps what its class stored must know all of them, not only the
//! Mixins on its own class (`review-walker-closed` B7: a handler on another class stored
//! `ResourceKey.identifier`). A field that never was final is open the same way: the scan is also
//! asked about those that `game_member_gate`'s table has. It reads every class of every mod jar
//! once. A field may be stored when a class
//!
//! * has a `putfield` or `putstatic` of it: by its owner's name, by that of a game class that
//!   inherits it, or by that of a mod class that inherits it. A mod class that has a field of the
//!   same name and type of its own stores that one. A Mixin's `@Shadow` is such a field: what it
//!   stores is the gates' own question;
//! * holds the field's name as a string beside the owner's name, as a class or as text, and hands
//!   that string to code that may look a field up by it ([`spent`]), itself or through a private
//!   or static method of its own. That is what reflection, a `VarHandle`, a `MethodHandle` setter,
//!   `Unsafe` or a field updater needs, whichever class then makes the store;
//! * cannot be read.
//!
//! What it cannot see is a name that a mod computes, reads from a file, or reads out of another
//! class's constant.
use crate::runtime::game_member_gate::game_ancestors;
use crate::runtime::{ClassFile, Cp, MethodRef};
use std::collections::{BTreeMap, BTreeSet};

/// See the module docs.
#[derive(Clone, Debug, Default)]
pub struct FieldScan {
    /// Owner → its fields, `name:descriptor`.
    fields: BTreeMap<String, BTreeSet<String>>,
    /// The other way round.
    owners: BTreeMap<String, BTreeSet<String>>,
    stored: BTreeSet<String>,
    /// Each class of the jars with its superclass and which of the asked `name:descriptor`s it has
    /// itself. Two jars may have a class of one name.
    classes: BTreeMap<String, Vec<(String, BTreeSet<String>)>>,
    /// Stores that name a class which does not declare an asked field: the class and
    /// `name:descriptor`.
    inherited: BTreeSet<(String, String)>,
    broken: Option<String>,
}

impl FieldScan {
    /// Look for stores of these fields, `owner#name:descriptor`.
    pub fn new(fields: &[String]) -> Self {
        let mut scan = Self::default();
        for field in fields {
            match field.split_once('#') {
                Some((owner, member)) if member.contains(':') => {
                    let mine = scan.fields.entry(owner.to_owned()).or_default();
                    mine.insert(member.to_owned());
                    let owners = scan.owners.entry(member.to_owned()).or_default();
                    owners.insert(owner.to_owned());
                }
                _ => scan.broken = Some(format!("the field {field}")),
            }
        }
        scan
    }

    /// One `.class` entry of a jar. Bytes without the class file magic define no class.
    pub fn add(&mut self, entry: &str, bytes: &[u8]) {
        if self.broken.is_some() || !bytes.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]) {
            return;
        }
        let Ok(file) = ClassFile::parse(bytes) else {
            if entry.rsplit('/').next() == Some("module-info.class") {
                return; // A module's description. The JVM defines no class from one.
            }
            self.broken = Some(format!("unreadable class {entry}"));
            return;
        };
        let has = file
            .fields
            .iter()
            .map(|field| format!("{}:{}", field.name, field.descriptor))
            .filter(|member| self.owners.contains_key(member))
            .collect();
        let class = self.classes.entry(file.name.clone()).or_default();
        class.push((file.super_name.clone(), has));
        for method in &file.methods {
            let Some(code) = method.code.as_deref() else {
                continue;
            };
            let Some(stores) = puts(&file, code) else {
                self.broken = Some(format!("unreadable code in {entry}"));
                return;
            };
            for (owner, member) in stores {
                if self.fields.get(&owner).is_some_and(|f| f.contains(&member)) {
                    self.stored.insert(format!("{owner}#{member}"));
                } else if self.owners.contains_key(&member) {
                    self.inherited.insert((owner, member));
                }
            }
        }
        self.named(&file);
    }

    /// The fields whose name is a string of `file` beside their owner's name.
    fn named(&mut self, file: &ClassFile) {
        let strings: BTreeSet<&str> = file
            .pool
            .iter()
            .filter_map(|entry| match entry {
                Cp::String(at) => match file.pool.get(usize::from(*at)) {
                    Some(Cp::Utf8(text)) => Some(text.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        if strings.is_empty() {
            return;
        }
        let owners: BTreeSet<String> = file
            .pool
            .iter()
            .filter_map(|entry| match entry {
                Cp::Utf8(text) => Some(text.as_str()),
                _ => None,
            })
            .filter(|text| text.contains(['.', '/']))
            .flat_map(class_names)
            .filter(|name| self.fields.contains_key(name))
            .collect();
        for owner in owners {
            for member in &self.fields[&owner] {
                let name = member.split(':').next().unwrap_or_default();
                if strings.contains(name) && !spent(file, name) {
                    self.stored.insert(format!("{owner}#{member}"));
                }
            }
        }
    }

    /// Join another worker's part of the scan.
    pub fn merge(&mut self, other: Self) {
        self.stored.extend(other.stored);
        self.inherited.extend(other.inherited);
        for (class, versions) in other.classes {
            self.classes.entry(class).or_default().extend(versions);
        }
        if self.broken.is_none() {
            self.broken = other.broken;
        }
    }

    /// The fields that may be stored, or why it is not known.
    pub fn finish(mut self) -> Result<BTreeSet<String>, String> {
        if let Some(why) = self.broken {
            return Err(why);
        }
        for (class, member) in &self.inherited {
            for owner in &self.owners[member] {
                if inherits(&self.classes, class, member, owner, 64) {
                    self.stored.insert(format!("{owner}#{member}"));
                }
            }
        }
        Ok(self.stored)
    }
}

/// Whether a store that names `class` may reach the field `member` of the game class `owner`.
fn inherits(
    classes: &BTreeMap<String, Vec<(String, BTreeSet<String>)>>,
    class: &str,
    member: &str,
    owner: &str,
    depth: usize,
) -> bool {
    if let Some(versions) = classes.get(class) {
        return versions.iter().any(|(parent, has)| {
            !has.contains(member)
                && (depth == 0 || inherits(classes, parent, member, owner, depth - 1))
        });
    }
    // A class of the JDK or of a library inherits no field of the game. A game class the table
    // does not know may.
    match game_ancestors(class) {
        Some(ancestors) => ancestors.contains(&owner),
        None => class.starts_with("net/minecraft/") || class.starts_with("com/mojang/"),
    }
}

/// The class names a text may spell: itself, or the parts of a descriptor or a signature. An
/// owner is always in a package, so a name without one is none.
fn class_names(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '/' | '.' | '$' | '_'))
        .filter(|part| part.contains(['.', '/']))
        .flat_map(|part| [Some(part), part.strip_prefix('L')])
        .flatten()
        .map(|part| part.replace('.', "/"))
}

/// Whether every use of the string `name` in `file` ends in a call that looks up no field by it.
fn spent(file: &ClassFile, name: &str) -> bool {
    let constant = |at: u16| {
        matches!(file.pool.get(usize::from(at)), Some(Cp::String(text))
            if matches!(file.pool.get(usize::from(*text)), Some(Cp::Utf8(text)) if text.as_str() == name))
    };
    let mut unused: BTreeSet<u16> = (0..=u16::MAX)
        .take(file.pool.len())
        .filter(|&at| constant(at))
        .collect();
    for (at, entry) in file.pool.iter().enumerate() {
        // The component names of a record, for its `toString`.
        if matches!(entry, Cp::InvokeDynamic { .. })
            && let Ok(at) = u16::try_from(at)
            && let Some(names) = file.record_component_names(at)
            && names.iter().any(|component| component == name)
            && let Cp::InvokeDynamic { bootstrap, .. } = entry
            && let Some(method) = file.bootstrap_methods.get(usize::from(*bootstrap))
        {
            unused.retain(|index| !method.arguments.contains(index));
        }
    }
    for method in &file.methods {
        let Some(code) = method.code.as_deref() else {
            continue;
        };
        let mut pc = 0;
        while pc < code.len() {
            let at = match code[pc] {
                0x12 => code.get(pc + 1).map(|&at| u16::from(at)),
                0x13 => code
                    .get(pc + 1..pc + 3)
                    .map(|at| u16::from_be_bytes([at[0], at[1]])),
                _ => None,
            };
            if let Some(at) = at.filter(|&at| constant(at)) {
                if !leads_to_no_lookup(file, code, pc, 2) {
                    return false;
                }
                unused.remove(&at);
            }
            match crate::runtime::reference_identity::instruction_length(code, pc) {
                Some(length) => pc += length,
                None => return false,
            }
        }
    }
    // What no code loads is some annotation's, constant's or call site's.
    unused.is_empty()
}

/// Whether the text that the instruction at `pc` loads goes to a call that looks up no field by it,
/// or to a method of `file` that no other class overrides and that hands it on to nothing else.
fn leads_to_no_lookup(file: &ClassFile, code: &[u8], pc: usize, depth: usize) -> bool {
    let Some((to, above)) = handed_to(file, code, pc) else {
        return false;
    };
    if looks_up_nothing(&to, above == 0) {
        return true;
    }
    if depth == 0 || to.owner != file.name {
        return false;
    }
    let Some(method) = file
        .methods
        .iter()
        .find(|m| m.name == to.name && m.descriptor == to.descriptor)
        .filter(|m| m.access & 0x000A != 0)
    else {
        return false;
    };
    let arguments: usize = crate::runtime::descriptor_arguments(&to.descriptor)
        .iter()
        .map(|a| crate::runtime::reference_identity::words(a))
        .sum();
    let (Some(code), Some(slot)) = (method.code.as_deref(), arguments.checked_sub(above + 1))
    else {
        return false;
    };
    let slot = slot + usize::from(method.access & 0x0008 == 0);
    let mut pc = 0;
    while pc < code.len() {
        let loads = match code[pc] {
            0x19 => code.get(pc + 1).map(|&at| usize::from(at)),
            op @ 0x2a..=0x2d => Some(usize::from(op - 0x2a)),
            0xc4 => return false,
            _ => None,
        };
        if loads == Some(slot) && !leads_to_no_lookup(file, code, pc, depth - 1) {
            return false;
        }
        match crate::runtime::reference_identity::instruction_length(code, pc) {
            Some(length) => pc += length,
            None => return false,
        }
    }
    true
}

/// Whether the methods of `owner` leave a text they are given to texts: the codecs, JSON trees and
/// commands of the libraries, and the game, which names no field by a string. `last` when the
/// text is the last argument.
fn looks_up_nothing(to: &MethodRef, last: bool) -> bool {
    let owner = to.owner.as_str();
    if owner == "java/util/Objects" {
        // The message of the exception.
        return last && to.descriptor == "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;";
    }
    matches!(
        owner,
        "java/lang/String" | "java/lang/StringBuilder" | "kotlin/jvm/internal/Intrinsics"
    ) || [
        "com/google/gson/",
        "com/mojang/brigadier/",
        "com/mojang/serialization/",
        "net/minecraft/",
        "org/slf4j/",
    ]
    .iter()
    .any(|package| owner.starts_with(package))
}

/// The method that takes the constant which the instruction at `pc` loads, when nothing but
/// straight code lies between, and how many words of its arguments are above it. `None`: it goes elsewhere, or
/// that is not told.
fn handed_to(file: &ClassFile, code: &[u8], mut pc: usize) -> Option<(MethodRef, usize)> {
    use crate::runtime::reference_identity::{fixed_effect, instruction_length, words};
    // Words on the stack above the constant.
    let mut above = 0usize;
    loop {
        pc += instruction_length(code, pc)?;
        let op = *code.get(pc)?;
        let index = || Some(u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]));
        let (pops, pushes) = match op {
            0x12 | 0x13 => (0, 1),
            0x15..=0x19 => (0, 1 + usize::from(matches!(op, 0x16 | 0x18))),
            0x1a..=0x2d => (0, 1 + usize::from(matches!((op - 0x1a) / 4, 1 | 3))),
            0x59..=0x5e => {
                let (copied, below) =
                    [(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)][usize::from(op - 0x59)];
                (copied + below, 2 * copied + below)
            }
            0x5f => (2, 2),
            0xb2..=0xb5 => {
                let size = words(&file.field_ref(index()?).ok()?.descriptor);
                [(0, size), (size, 0), (1, size), (1 + size, 0)][usize::from(op - 0xb2)]
            }
            0xb6..=0xba => {
                let method = if op == 0xba {
                    MethodRef {
                        owner: String::new(),
                        name: String::new(),
                        descriptor: file.invoke_dynamic_descriptor(index()?).ok()?,
                    }
                } else {
                    file.method_ref(index()?).ok()?
                };
                let descriptor = &method.descriptor;
                let arguments = crate::runtime::descriptor_arguments(descriptor);
                let taken = arguments.iter().map(|a| words(a)).sum::<usize>()
                    + usize::from(matches!(op, 0xb6 | 0xb7 | 0xb9));
                let back = words(descriptor.rsplit(')').next().unwrap_or_default());
                if above < taken {
                    return Some((method, above));
                }
                (taken, back)
            }
            0xbb => (0, 1),
            0xc0 if above > 0 => (1, 1),
            // Control goes on elsewhere, or a local is stored.
            0x36..=0x4e | 0x99..=0xb1 | 0xbf | 0xc4..=0xc9 => return None,
            _ => fixed_effect(op)?,
        };
        above = above.checked_sub(pops)? + pushes;
    }
}

/// The fields `code` stores, as `(owner, name:descriptor)`.
fn puts(file: &ClassFile, code: &[u8]) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        if matches!(code[pc], 0xb3 | 0xb5) {
            let at = u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]);
            let field = file.field_ref(at).ok()?;
            out.push((field.owner, format!("{}:{}", field.name, field.descriptor)));
        }
        pc += crate::runtime::reference_identity::instruction_length(code, pc)?;
    }
    Some(out)
}

#[cfg(test)]
#[path = "field_stores_tests.rs"]
mod tests;
