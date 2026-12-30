//! Which game fields some mod class may store.
//!
//! `mutable` in a class tweaker takes `final` off a field for every class of the launch, so
//! whatever says that a field keeps what its class stored must know all of them, not only the
//! Mixins on its own class (`review-walker-closed` B7: a handler on another class stored
//! `ResourceKey.identifier`). A field that never was final is open the same way, and reflective
//! (`Field.set`), `VarHandle`, `MethodHandles.Lookup`, `Atomic*FieldUpdater` and `Unsafe` APIs
//! can mutate final instance (and via `Unsafe`, static) fields without any class tweaker at all.
//!
//! The scan reads every class of every mod jar once and records a [`FieldStores`] summary:
//!
//! * **Direct bytecode stores** (`putfield` / `putstatic`): by the field's owner, by a game class
//!   that inherits it, or by a mod class that inherits it. A mod class that declares a field of
//!   the same name and descriptor stores its own. Direct stores on final fields only affect fields
//!   opened by a class tweaker (otherwise the JVM rejects them).
//! * **Named string literals beside the owner** (`named`): a constant string equal to a watched
//!   field name in a class that also names the field's owner, unless every load of that string
//!   reaches a terminal call that cannot look up or build a field name ([`looks_up_nothing`]).
//!   `StringBuilder` and `String`-returning methods such as `intern()` are NOT terminal sinks.
//! * **Reflective / `VarHandle` / `Lookup` / `Atomic*FieldUpdater` / `Unsafe` API calls**
//!   (`scan_reflective`): explicit bytecode scan of `Class.getDeclaredField(s)` / `getField(s)`,
//!   `MethodHandles$Lookup.{findSetter,findStaticSetter,findVarHandle,findStaticVarHandle,unreflectSetter,unreflectVarHandle}`,
//!   `Atomic{Reference,Integer,Long}FieldUpdater.newUpdater`, and `sun/misc/Unsafe` /
//!   `jdk/internal/misc/Unsafe` mutators/offset queries. When the target class or field name
//!   cannot be proved to be a straight-line constant (e.g. built at run time with `StringBuilder`
//!   or passed as a parameter), the scan fails closed to `reflective_owners`, matching field names,
//!   `any_reflective`, or `any_unsafe`.
//! * **Unreadable classes** fail closed (`Err`).
use crate::runtime::game_member_gate::{game_ancestors, game_class};
use crate::runtime::{ClassFile, Cp, MethodRef};
use std::collections::{BTreeMap, BTreeSet};

/// Bumped whenever the scan's soundness rules change (for `Selection::feed_cache_schema`).
pub(crate) const SCHEMA_VERSION: &[u8] = b"field-stores-v3";

/// What [`FieldScan::finish`] proved about field stores across a launch's mod jars.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldStores {
    /// Exact fields (`owner#name:descriptor`) reached by `putfield`/`putstatic`.
    pub direct: BTreeSet<String>,
    /// Exact fields (`owner#name:descriptor`) reached by reflection, `VarHandle`, `Lookup`,
    /// `Atomic*FieldUpdater`, or a non-spent field-name literal beside the owner.
    pub reflective: BTreeSet<String>,
    /// Game owners (`net/minecraft/...` or `com/mojang/...`) whose fields may all be reflectively
    /// mutated (e.g. `Owner.class.getDeclaredFields()` or `Owner.class.getDeclaredField(dyn)`).
    pub reflective_owners: BTreeSet<String>,
    /// Some class calls a reflective/`VarHandle`/`Lookup`/`Atomic*FieldUpdater` field API on an
    /// unknown `Class` with a non-literal field name (or `getDeclaredFields`/`getFields` on an
    /// unknown `Class`), so any field of any class may be stored.
    pub any_reflective: bool,
    /// Some class calls `Unsafe` field mutation or offset APIs, so any field may be stored.
    pub any_unsafe: bool,
}

impl FieldStores {
    /// Whether `owner#name:descriptor` may be stored by a class of the launch.
    /// `open` is true when the field is non-final or a class tweaker removed `final`.
    pub fn may_store(&self, owner: &str, name: &str, descriptor: &str, open: bool) -> bool {
        if self.any_unsafe || self.any_reflective || self.reflective_owners.contains(owner) {
            return true;
        }
        let key = format!("{owner}#{name}:{descriptor}");
        if self.reflective.contains(&key) {
            return true;
        }
        open && self.direct.contains(&key)
    }

    /// Convenience for tests and logging: whether `owner#name:descriptor` may be stored assuming
    /// `open = true` (matches the prior `BTreeSet::contains` semantics on `owner#name:descriptor`).
    pub fn contains(&self, field: &str) -> bool {
        let Some((owner, rest)) = field.split_once('#') else {
            return self.any_unsafe || self.any_reflective;
        };
        let Some((name, descriptor)) = rest.split_once(':') else {
            return self.any_unsafe || self.any_reflective;
        };
        self.may_store(owner, name, descriptor, true)
    }

    /// Summary count for diagnostics.
    pub fn exact_count(&self) -> usize {
        self.direct.union(&self.reflective).count()
    }
}

/// See the module docs.
#[derive(Clone, Debug, Default)]
pub struct FieldScan {
    /// Owner → its fields, `name:descriptor`.
    fields: BTreeMap<String, BTreeSet<String>>,
    /// `name:descriptor` → its owners.
    owners: BTreeMap<String, BTreeSet<String>>,
    /// Field short `name` → all watched `owner#name:descriptor` keys with that short name.
    by_name: BTreeMap<String, BTreeSet<String>>,
    stores: FieldStores,
    /// Each class of the jars with its superclass and which of the asked `name:descriptor`s it has
    /// itself. Two jars may have a class of one name.
    classes: BTreeMap<String, Vec<(String, BTreeSet<String>)>>,
    /// Direct bytecode stores that name a class which does not declare an asked field:
    /// `(class, name:descriptor)`.
    inherited: BTreeSet<(String, String)>,
    /// Reflective `getField` / `getFields` on a class that may inherit game fields:
    /// `(class, Option<field_name>)`.
    inherited_reflective: BTreeSet<(String, Option<String>)>,
    broken: Option<String>,
}

impl FieldScan {
    /// Look for stores of these fields, `owner#name:descriptor`.
    pub fn new(fields: &[String]) -> Self {
        let mut scan = Self::default();
        for field in fields {
            match field.split_once('#') {
                Some((owner, member)) if member.contains(':') => {
                    let short = member.split(':').next().unwrap_or_default();
                    scan.fields
                        .entry(owner.to_owned())
                        .or_default()
                        .insert(member.to_owned());
                    scan.owners
                        .entry(member.to_owned())
                        .or_default()
                        .insert(owner.to_owned());
                    scan.by_name
                        .entry(short.to_owned())
                        .or_default()
                        .insert(field.clone());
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
                    self.stores.direct.insert(format!("{owner}#{member}"));
                } else if self.owners.contains_key(&member) {
                    self.inherited.insert((owner, member));
                }
            }
            if !self.scan_reflective(&file, code) {
                self.broken = Some(format!("unreadable code in {entry}"));
                return;
            }
        }
        self.named(&file);
    }

    /// Scan bytecode calls to reflection, `MethodHandles.Lookup`, `Atomic*FieldUpdater`, and
    /// `Unsafe`. Returns `false` if the bytecode cannot be decoded.
    fn scan_reflective(&mut self, file: &ClassFile, code: &[u8]) -> bool {
        let Some(targets) = branch_targets(code) else {
            return false;
        };
        let mut pc = 0usize;
        let mut prev_pcs: Vec<(usize, u8)> = Vec::new();
        while pc < code.len() {
            if targets.contains(&pc) {
                prev_pcs.clear();
            }
            let op = code[pc];
            if matches!(op, 0xb6..=0xb9) {
                let Some(bytes) = code.get(pc + 1..pc + 3) else {
                    return false;
                };
                let at = u16::from_be_bytes([bytes[0], bytes[1]]);
                let Ok(call) = file.method_ref(at) else {
                    return false;
                };
                self.check_reflective_call(file, code, &prev_pcs, &call);
            }
            prev_pcs.push((pc, op));
            match crate::runtime::reference_identity::instruction_length(code, pc) {
                Some(length) => pc += length,
                None => return false,
            }
        }
        true
    }

    fn check_reflective_call(
        &mut self,
        file: &ClassFile,
        code: &[u8],
        prev: &[(usize, u8)],
        call: &MethodRef,
    ) {
        let owner = call.owner.as_str();
        let name = call.name.as_str();
        let desc = call.descriptor.as_str();
        if matches!(owner, "sun/misc/Unsafe" | "jdk/internal/misc/Unsafe") {
            if name.starts_with("put")
                || name.starts_with("compareAndSwap")
                || name.starts_with("compareAndSet")
                || name.starts_with("getAndSet")
                || name.starts_with("getAndAdd")
                || matches!(
                    name,
                    "objectFieldOffset" | "staticFieldOffset" | "staticFieldBase"
                )
            {
                self.stores.any_unsafe = true;
            }
            return;
        }
        if owner == "java/lang/Class" {
            match (name, desc) {
                ("getDeclaredFields", "()[Ljava/lang/reflect/Field;") => {
                    match literal_class_before(file, code, prev, 0) {
                        Some(cls) => self.mark_reflective_owner(&cls, false),
                        None => self.stores.any_reflective = true,
                    }
                }
                ("getFields", "()[Ljava/lang/reflect/Field;") => {
                    match literal_class_before(file, code, prev, 0) {
                        Some(cls) => self.mark_reflective_owner(&cls, true),
                        None => self.stores.any_reflective = true,
                    }
                }
                (
                    "getDeclaredField" | "getField",
                    "(Ljava/lang/String;)Ljava/lang/reflect/Field;",
                ) => {
                    let inherited = name == "getField";
                    let field_lit = literal_string_before(file, code, prev, 0);
                    let cls_lit = field_lit
                        .as_ref()
                        .and_then(|_| literal_class_before(file, code, prev, 1));
                    self.record_reflective_lookup(
                        cls_lit.as_deref(),
                        field_lit.as_deref(),
                        inherited,
                    );
                }
                _ => {}
            }
            return;
        }
        if owner == "java/lang/invoke/MethodHandles$Lookup" {
            match name {
                "unreflectSetter" | "unreflectVarHandle" => {
                    self.stores.any_reflective = true;
                }
                "findSetter" | "findStaticSetter" | "findVarHandle" | "findStaticVarHandle" => {
                    // Signature: (Class refc, String name, Class type) -> MethodHandle/VarHandle
                    // On stack (top to bottom): type (offset 0), name (offset 1), refc (offset 2).
                    let type_ok = literal_class_or_primitive_before(file, code, prev, 0);
                    let field_lit = type_ok
                        .then(|| literal_string_before(file, code, prev, 1))
                        .flatten();
                    let cls_lit = field_lit
                        .as_ref()
                        .and_then(|_| literal_class_before(file, code, prev, 2));
                    self.record_reflective_lookup(cls_lit.as_deref(), field_lit.as_deref(), true);
                }
                _ => {}
            }
            return;
        }
        if matches!(
            owner,
            "java/util/concurrent/atomic/AtomicReferenceFieldUpdater"
                | "java/util/concurrent/atomic/AtomicIntegerFieldUpdater"
                | "java/util/concurrent/atomic/AtomicLongFieldUpdater"
        ) && name == "newUpdater"
        {
            // (Class tclass, [Class vclass,] String fieldName)
            let field_lit = literal_string_before(file, code, prev, 0);
            let cls_lit = field_lit.as_ref().and_then(|_| {
                if owner.ends_with("AtomicReferenceFieldUpdater") {
                    literal_class_or_primitive_before(file, code, prev, 1)
                        .then(|| literal_class_before(file, code, prev, 2))
                        .flatten()
                } else {
                    literal_class_before(file, code, prev, 1)
                }
            });
            self.record_reflective_lookup(cls_lit.as_deref(), field_lit.as_deref(), false);
        }
    }

    fn mark_reflective_owner(&mut self, cls: &str, include_inherited: bool) {
        if self.fields.contains_key(cls) || game_class(cls) {
            self.stores.reflective_owners.insert(cls.to_owned());
        }
        if include_inherited {
            self.inherited_reflective.insert((cls.to_owned(), None));
        }
    }

    fn record_reflective_lookup(
        &mut self,
        cls: Option<&str>,
        field_name: Option<&str>,
        include_inherited: bool,
    ) {
        match (cls, field_name) {
            (Some(cls), Some(field_name)) => {
                if let Some(members) = self.fields.get(cls) {
                    for member in members {
                        if member.split(':').next() == Some(field_name) {
                            self.stores.reflective.insert(format!("{cls}#{member}"));
                        }
                    }
                }
                if include_inherited {
                    self.inherited_reflective
                        .insert((cls.to_owned(), Some(field_name.to_owned())));
                }
            }
            (Some(cls), None) => {
                self.mark_reflective_owner(cls, include_inherited);
            }
            (None, Some(field_name)) => {
                if let Some(keys) = self.by_name.get(field_name) {
                    self.stores.reflective.extend(keys.iter().cloned());
                }
            }
            (None, None) => {
                self.stores.any_reflective = true;
            }
        }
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
                    self.stores.reflective.insert(format!("{owner}#{member}"));
                }
            }
        }
    }

    /// Join another worker's part of the scan.
    pub fn merge(&mut self, other: Self) {
        self.stores.direct.extend(other.stores.direct);
        self.stores.reflective.extend(other.stores.reflective);
        self.stores
            .reflective_owners
            .extend(other.stores.reflective_owners);
        self.stores.any_reflective |= other.stores.any_reflective;
        self.stores.any_unsafe |= other.stores.any_unsafe;
        self.inherited.extend(other.inherited);
        self.inherited_reflective.extend(other.inherited_reflective);
        for (class, versions) in other.classes {
            self.classes.entry(class).or_default().extend(versions);
        }
        if self.broken.is_none() {
            self.broken = other.broken;
        }
    }

    /// The fields that may be stored, or why it is not known.
    pub fn finish(mut self) -> Result<FieldStores, String> {
        if let Some(why) = self.broken {
            return Err(why);
        }
        for (class, member) in &self.inherited {
            for owner in &self.owners[member] {
                if inherits(&self.classes, class, member, owner, 64) {
                    self.stores.direct.insert(format!("{owner}#{member}"));
                }
            }
        }
        for (class, field_name) in &self.inherited_reflective {
            match field_name {
                None => {
                    for owner in self.fields.keys() {
                        if class == owner || inherits_owner(&self.classes, class, owner, 64) {
                            self.stores.reflective_owners.insert(owner.clone());
                        }
                    }
                }
                Some(short) => {
                    if let Some(keys) = self.by_name.get(short) {
                        for key in keys {
                            let Some((owner, member)) = key.split_once('#') else {
                                continue;
                            };
                            if class == owner || inherits(&self.classes, class, member, owner, 64) {
                                self.stores.reflective.insert(key.clone());
                            }
                        }
                    }
                }
            }
        }
        Ok(self.stores)
    }
}

/// Whether `class` may be a subclass of game class `owner`.
fn inherits_owner(
    classes: &BTreeMap<String, Vec<(String, BTreeSet<String>)>>,
    class: &str,
    owner: &str,
    depth: usize,
) -> bool {
    if class == owner {
        return true;
    }
    if let Some(versions) = classes.get(class) {
        return versions
            .iter()
            .any(|(parent, _)| depth == 0 || inherits_owner(classes, parent, owner, depth - 1));
    }
    match game_ancestors(class) {
        Some(ancestors) => ancestors.contains(&owner),
        None => class.starts_with("net/minecraft/") || class.starts_with("com/mojang/"),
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

fn ldc_index(code: &[u8], pc: usize, op: u8) -> Option<u16> {
    match op {
        0x12 => code.get(pc + 1).map(|&at| u16::from(at)),
        0x13 => code
            .get(pc + 1..pc + 3)
            .map(|b| u16::from_be_bytes([b[0], b[1]])),
        _ => None,
    }
}

fn literal_string_at(file: &ClassFile, code: &[u8], pc: usize, op: u8) -> Option<String> {
    let at = ldc_index(code, pc, op)?;
    match file.pool.get(usize::from(at)) {
        Some(Cp::String(text)) => match file.pool.get(usize::from(*text)) {
            Some(Cp::Utf8(s)) => Some(s.to_string()),
            _ => None,
        },
        _ => None,
    }
}

fn literal_class_at(file: &ClassFile, code: &[u8], pc: usize, op: u8) -> Option<String> {
    let at = ldc_index(code, pc, op)?;
    match file.pool.get(usize::from(at)) {
        Some(Cp::Class(name)) => match file.pool.get(usize::from(*name)) {
            Some(Cp::Utf8(s)) => Some(s.to_string()),
            _ => None,
        },
        _ => None,
    }
}

/// Read the literal string loaded `back` instructions before the current call.
fn literal_string_before(
    file: &ClassFile,
    code: &[u8],
    prev: &[(usize, u8)],
    back: usize,
) -> Option<String> {
    let &(pc, op) = prev.len().checked_sub(back + 1).and_then(|i| prev.get(i))?;
    literal_string_at(file, code, pc, op)
}

/// Read the literal `Class` (either `ldc Class` or `Class.forName("...")`) loaded `back`
/// instructions before the current call.
fn literal_class_before(
    file: &ClassFile,
    code: &[u8],
    prev: &[(usize, u8)],
    back: usize,
) -> Option<String> {
    let idx = prev.len().checked_sub(back + 1)?;
    let (pc, op) = prev[idx];
    if let Some(cls) = literal_class_at(file, code, pc, op) {
        return Some(cls);
    }
    if op == 0xb8
        && let Some(bytes) = code.get(pc + 1..pc + 3)
        && let Ok(m) = file.method_ref(u16::from_be_bytes([bytes[0], bytes[1]]))
        && m.owner == "java/lang/Class"
        && m.name == "forName"
        && m.descriptor == "(Ljava/lang/String;)Ljava/lang/Class;"
        && let Some(&(prev_pc, prev_op)) = idx.checked_sub(1).and_then(|i| prev.get(i))
    {
        return literal_string_at(file, code, prev_pc, prev_op).map(|s| s.replace('.', "/"));
    }
    None
}

/// Whether the instruction `back` steps before the call pushes a single `Class` literal or
/// primitive `.TYPE` (`Integer.TYPE`, etc.) — used only to count stack positions cleanly.
fn literal_class_or_primitive_before(
    file: &ClassFile,
    code: &[u8],
    prev: &[(usize, u8)],
    back: usize,
) -> bool {
    if literal_class_before(file, code, prev, back).is_some() {
        return true;
    }
    let Some(&(pc, op)) = prev.len().checked_sub(back + 1).and_then(|i| prev.get(i)) else {
        return false;
    };
    if op == 0xb2
        && let Some(bytes) = code.get(pc + 1..pc + 3)
        && let Ok(f) = file.field_ref(u16::from_be_bytes([bytes[0], bytes[1]]))
        && f.name == "TYPE"
        && f.descriptor == "Ljava/lang/Class;"
    {
        return true;
    }
    false
}

/// Collect every branch target offset in `code` so straight-line `ldc` matching never crosses a
/// basic-block boundary.
fn branch_targets(code: &[u8]) -> Option<BTreeSet<usize>> {
    let mut targets = BTreeSet::new();
    let mut pc = 0usize;
    while pc < code.len() {
        let op = code[pc];
        match op {
            0x99..=0xa8 | 0xc6 | 0xc7 => {
                let delta = i16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]);
                if let Ok(dst) = usize::try_from(pc as isize + isize::from(delta)) {
                    targets.insert(dst);
                }
            }
            0xc8 | 0xc9 => {
                let delta = i32::from_be_bytes([
                    *code.get(pc + 1)?,
                    *code.get(pc + 2)?,
                    *code.get(pc + 3)?,
                    *code.get(pc + 4)?,
                ]);
                if let Ok(dst) = usize::try_from(pc as isize + delta as isize) {
                    targets.insert(dst);
                }
            }
            0xaa => {
                let aligned = (pc + 4) & !3;
                let def = i32::from_be_bytes(code.get(aligned..aligned + 4)?.try_into().ok()?);
                let low = i32::from_be_bytes(code.get(aligned + 4..aligned + 8)?.try_into().ok()?);
                let high =
                    i32::from_be_bytes(code.get(aligned + 8..aligned + 12)?.try_into().ok()?);
                if let Ok(dst) = usize::try_from(pc as isize + def as isize) {
                    targets.insert(dst);
                }
                let count = usize::try_from(i64::from(high) - i64::from(low) + 1).ok()?;
                for i in 0..count {
                    let off = aligned + 12 + i * 4;
                    let delta = i32::from_be_bytes(code.get(off..off + 4)?.try_into().ok()?);
                    if let Ok(dst) = usize::try_from(pc as isize + delta as isize) {
                        targets.insert(dst);
                    }
                }
            }
            0xab => {
                let aligned = (pc + 4) & !3;
                let def = i32::from_be_bytes(code.get(aligned..aligned + 4)?.try_into().ok()?);
                let npairs = usize::try_from(i32::from_be_bytes(
                    code.get(aligned + 4..aligned + 8)?.try_into().ok()?,
                ))
                .ok()?;
                if let Ok(dst) = usize::try_from(pc as isize + def as isize) {
                    targets.insert(dst);
                }
                for i in 0..npairs {
                    let off = aligned + 8 + i * 8 + 4;
                    let delta = i32::from_be_bytes(code.get(off..off + 4)?.try_into().ok()?);
                    if let Ok(dst) = usize::try_from(pc as isize + delta as isize) {
                        targets.insert(dst);
                    }
                }
            }
            _ => {}
        }
        pc += crate::runtime::reference_identity::instruction_length(code, pc)?;
    }
    Some(targets)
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

/// Whether `to` is a terminal sink that cannot look up a field by the string and cannot return a
/// derived string that later reaches reflection. `StringBuilder` and `String`-returning methods
/// (e.g. `String.intern`, `trim`, `substring`, `concat`) are NOT terminal sinks.
fn looks_up_nothing(to: &MethodRef, last: bool) -> bool {
    let owner = to.owner.as_str();
    if owner == "java/util/Objects" {
        // The message of the exception.
        return last && to.descriptor == "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;";
    }
    if owner == "java/lang/String" {
        // Only primitive- or void-returning inspections (equals, startsWith, length, indexOf, etc.);
        // never String-returning transforms like intern(), trim(), concat(), toString().
        let ret = to.descriptor.rsplit(')').next().unwrap_or_default();
        return matches!(ret, "Z" | "B" | "C" | "S" | "I" | "J" | "F" | "D" | "V");
    }
    owner == "kotlin/jvm/internal/Intrinsics"
        || [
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
/// straight code lies between, and how many words of its arguments are above it. `None`: it goes
/// elsewhere, or that is not told.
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
