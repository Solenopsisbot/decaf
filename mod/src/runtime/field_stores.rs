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
pub(crate) const SCHEMA_VERSION: &[u8] = b"field-stores-v4";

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
    /// Direct bytecode reads (`getstatic`/`getfield`) of array-typed fields on a class that may
    /// inherit a watched game array field: `(class, name:descriptor)`.
    inherited_array_reads: BTreeSet<(String, String)>,
    /// Reflective `getField` / `getFields` on a class that may inherit game fields:
    /// `(class, Option<field_name>)`.
    inherited_reflective: BTreeSet<(String, Option<String>)>,
    /// Classes targeted by `Method.invoke`, `Constructor.newInstance`,
    /// `Lookup.{findVirtual,findStatic,findSpecial,findConstructor}`, or a non-`ConstantBootstraps`
    /// `ConstantDynamic` bootstrap method. Resolved in `finish()`: scanned non-game mod classes
    /// whose bytecode was itself scanned are safe; game classes, subclasses of game classes, or
    /// unscanned JDK/library classes fail closed.
    method_handle_targets: BTreeSet<String>,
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
        self.scan_constant_pool(&file);
        for method in &file.methods {
            let Some(code) = method.code.as_deref() else {
                continue;
            };
            let handlers = file
                .exception_handlers(&method.name, &method.descriptor)
                .ok()
                .unwrap_or_default();
            if !self.scan_method(&file, code, &handlers) {
                self.broken = Some(format!("unreadable code in {entry}"));
                return;
            }
        }
        self.named(&file);
    }

    /// Scan constant-pool `ConstantDynamic` (tag 17) and field `MethodHandle` (tag 15) entries.
    fn scan_constant_pool(&mut self, file: &ClassFile) {
        for entry in &file.pool {
            match entry {
                Cp::Dynamic { bootstrap, nt } => {
                    self.check_constant_dynamic(file, *bootstrap, *nt);
                }
                Cp::MethodHandle {
                    reference_kind,
                    reference_index,
                } => match reference_kind {
                    // REF_putField (3) / REF_putStatic (4)
                    3 | 4 => match file.field_ref(*reference_index) {
                        Ok(field) => {
                            let member = format!("{}:{}", field.name, field.descriptor);
                            self.record_direct_put(&field.owner, &member);
                        }
                        Err(_) => self.stores.any_reflective = true,
                    },
                    // REF_getField (1) / REF_getStatic (2): array field reads expose mutable elements.
                    1 | 2 => match file.field_ref(*reference_index) {
                        Ok(field) if field.descriptor.starts_with('[') => {
                            let member = format!("{}:{}", field.name, field.descriptor);
                            self.record_array_read(&field.owner, &member);
                        }
                        Ok(_) => {}
                        Err(_) => self.stores.any_reflective = true,
                    },
                    _ => {}
                },
                _ => {}
            }
        }
    }

    fn check_constant_dynamic(&mut self, file: &ClassFile, bootstrap: u16, nt: u16) {
        let Some(bsm) = file.bootstrap_methods.get(usize::from(bootstrap)) else {
            self.stores.any_reflective = true;
            return;
        };
        let (nt_name, nt_desc) = match file.pool.get(usize::from(nt)) {
            Some(Cp::NameType { name, descriptor }) => match (
                file.pool.get(usize::from(*name)),
                file.pool.get(usize::from(*descriptor)),
            ) {
                (Some(Cp::Utf8(n)), Some(Cp::Utf8(d))) => (n.as_str(), d.as_str()),
                _ => {
                    self.stores.any_reflective = true;
                    return;
                }
            },
            _ => {
                self.stores.any_reflective = true;
                return;
            }
        };
        let bsm_ref = match file.pool.get(usize::from(bsm.method_ref)) {
            Some(Cp::MethodHandle {
                reference_index, ..
            }) => match file.method_ref(*reference_index) {
                Ok(m) => m,
                Err(_) => {
                    self.stores.any_reflective = true;
                    return;
                }
            },
            _ => {
                self.stores.any_reflective = true;
                return;
            }
        };
        if bsm_ref.owner == "java/lang/invoke/ConstantBootstraps" {
            match bsm_ref.name.as_str() {
                "fieldVarHandle" | "staticFieldVarHandle" => {
                    let cls = bsm
                        .arguments
                        .first()
                        .and_then(|&idx| pool_class_name(file, idx));
                    self.record_reflective_lookup(cls.as_deref(), Some(nt_name), true);
                }
                "arrayVarHandle" => {
                    let cls = bsm
                        .arguments
                        .first()
                        .and_then(|&idx| pool_class_name(file, idx));
                    self.mark_array_fields(cls.as_deref());
                }
                "getStaticFinal" => {
                    let cls = match bsm.arguments.first() {
                        Some(&idx) => pool_class_name(file, idx),
                        None => Some(file.name.clone()),
                    };
                    if nt_desc.starts_with('[') || cls.is_none() {
                        self.record_reflective_lookup(cls.as_deref(), Some(nt_name), true);
                    }
                }
                "nullConstant" | "primitiveClass" | "enumConstant" | "explicitCast" => {}
                "invoke" => match bsm
                    .arguments
                    .first()
                    .and_then(|&idx| file.pool.get(usize::from(idx)))
                {
                    Some(Cp::MethodHandle {
                        reference_kind,
                        reference_index,
                    }) if matches!(reference_kind, 5..=9) => {
                        match file.method_ref(*reference_index) {
                            Ok(m) => {
                                self.method_handle_targets.insert(m.owner);
                            }
                            Err(_) => self.stores.any_reflective = true,
                        }
                    }
                    _ => self.stores.any_reflective = true,
                },
                _ => self.stores.any_reflective = true,
            }
        } else {
            self.method_handle_targets.insert(bsm_ref.owner);
        }
    }

    fn record_direct_put(&mut self, owner: &str, member: &str) {
        if self
            .fields
            .get(owner)
            .is_some_and(|f| f.contains(member))
        {
            self.stores.direct.insert(format!("{owner}#{member}"));
        } else if self.owners.contains_key(member) {
            self.inherited.insert((owner.to_owned(), member.to_owned()));
        }
    }

    fn record_array_read(&mut self, owner: &str, member: &str) {
        if self
            .fields
            .get(owner)
            .is_some_and(|f| f.contains(member))
        {
            self.stores.reflective.insert(format!("{owner}#{member}"));
        } else if self.owners.contains_key(member) {
            self.inherited_array_reads
                .insert((owner.to_owned(), member.to_owned()));
        }
    }

    fn mark_array_fields(&mut self, arr_desc: Option<&str>) {
        let primitive_exact = arr_desc.filter(|d| {
            matches!(
                *d,
                "[Z" | "[B" | "[C" | "[S" | "[I" | "[J" | "[F" | "[D"
            )
        });
        for (owner, members) in &self.fields {
            for member in members {
                let Some(desc) = member.split(':').nth(1) else {
                    continue;
                };
                if !desc.starts_with('[') {
                    continue;
                }
                let matches = match primitive_exact {
                    Some(exact) => desc == exact,
                    None => match arr_desc {
                        Some(d) if d.starts_with('[') => {
                            // Java reference arrays are covariant (e.g. Object[] covers MapColor[]),
                            // while primitive arrays are invariant.
                            !matches!(
                                desc,
                                "[Z" | "[B" | "[C" | "[S" | "[I" | "[J" | "[F" | "[D"
                            )
                        }
                        _ => true,
                    },
                };
                if matches {
                    self.stores.reflective.insert(format!("{owner}#{member}"));
                }
            }
        }
    }

    /// Basic-block operand-stack scan of one method: records direct field stores, array-field
    /// reads, and every reflective / `MethodHandles` / `VarHandle` / `Atomic*FieldUpdater` /
    /// reflection-helper / `Unsafe` call using exact JVM operand-stack slots (never fragile
    /// instruction-count offsets). Returns `false` if the bytecode cannot be decoded.
    fn scan_method(
        &mut self,
        file: &ClassFile,
        code: &[u8],
        handlers: &[crate::runtime::ExceptionHandler],
    ) -> bool {
        use crate::runtime::reference_identity::{fixed_effect, instruction_length, words};
        let Some(mut targets) = branch_targets(code) else {
            return false;
        };
        for h in handlers {
            targets.insert(usize::from(h.handler_pc));
        }
        let mut stack: Vec<Slot> = Vec::new();
        let mut pc = 0usize;
        while pc < code.len() {
            if targets.contains(&pc) {
                stack.clear();
            }
            let op = code[pc];
            let Some(len) = instruction_length(code, pc) else {
                return false;
            };
            let u2 = |off: usize| -> Option<u16> {
                code.get(pc + off..pc + off + 2)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
            };
            match op {
                0x12 | 0x13 => {
                    let Some(at) = ldc_index(code, pc, op) else {
                        return false;
                    };
                    let slot = match file.pool.get(usize::from(at)) {
                        Some(Cp::String(text)) => match file.pool.get(usize::from(*text)) {
                            Some(Cp::Utf8(s)) => Slot::Str(s.to_string()),
                            _ => Slot::Unknown,
                        },
                        Some(Cp::Class(name)) => match file.pool.get(usize::from(*name)) {
                            Some(Cp::Utf8(s)) => Slot::Class(s.to_string()),
                            _ => Slot::Unknown,
                        },
                        _ => Slot::Unknown,
                    };
                    stack.push(slot);
                }
                0x14 => {
                    stack.push(Slot::Unknown);
                    stack.push(Slot::WideSecond);
                }
                0x15..=0x19 => {
                    stack.push(Slot::Unknown);
                    if matches!(op, 0x16 | 0x18) {
                        stack.push(Slot::WideSecond);
                    }
                }
                0x1a..=0x2d => {
                    stack.push(Slot::Unknown);
                    if matches!((op - 0x1a) / 4, 1 | 3) {
                        stack.push(Slot::WideSecond);
                    }
                }
                0x36..=0x3a => {
                    let n = 1 + usize::from(matches!(op, 0x37 | 0x39));
                    pop_words(&mut stack, n);
                }
                0x3b..=0x4e => {
                    let n = 1 + usize::from(matches!((op - 0x3b) / 4, 1 | 3));
                    pop_words(&mut stack, n);
                }
                0xc4 => match code.get(pc + 1).copied() {
                    Some(inner @ 0x15..=0x19) => {
                        stack.push(Slot::Unknown);
                        if matches!(inner, 0x16 | 0x18) {
                            stack.push(Slot::WideSecond);
                        }
                    }
                    Some(inner @ 0x36..=0x3a) => {
                        let n = 1 + usize::from(matches!(inner, 0x37 | 0x39));
                        pop_words(&mut stack, n);
                    }
                    Some(0x84) => {}
                    _ => stack.clear(),
                },
                0x57 => {
                    pop_words(&mut stack, 1);
                }
                0x58 => {
                    pop_words(&mut stack, 2);
                }
                0x59..=0x5e => {
                    let (n, m) =
                        [(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)][usize::from(op - 0x59)];
                    if stack.len() >= n + m {
                        let at = stack.len() - (n + m);
                        let top = stack[stack.len() - n..].to_vec();
                        stack.splice(at..at, top);
                    } else {
                        stack.clear();
                    }
                }
                0x5f => {
                    let slen = stack.len();
                    if slen >= 2 {
                        stack.swap(slen - 1, slen - 2);
                    } else {
                        stack.clear();
                    }
                }
                0xb2..=0xb5 => {
                    let Some(at) = u2(1) else {
                        return false;
                    };
                    let Ok(field) = file.field_ref(at) else {
                        return false;
                    };
                    let size = words(&field.descriptor);
                    let member = format!("{}:{}", field.name, field.descriptor);
                    match op {
                        0xb2 => {
                            // getstatic
                            if field.descriptor.starts_with('[') {
                                self.record_array_read(&field.owner, &member);
                            }
                            if field.name == "TYPE" && field.descriptor == "Ljava/lang/Class;" {
                                stack.push(Slot::PrimitiveType);
                            } else {
                                push_unknown(&mut stack, size);
                            }
                        }
                        0xb3 => {
                            // putstatic
                            pop_words(&mut stack, size);
                            self.record_direct_put(&field.owner, &member);
                        }
                        0xb4 => {
                            // getfield
                            pop_words(&mut stack, 1);
                            if field.descriptor.starts_with('[') {
                                self.record_array_read(&field.owner, &member);
                            }
                            push_unknown(&mut stack, size);
                        }
                        0xb5 => {
                            // putfield
                            pop_words(&mut stack, 1 + size);
                            self.record_direct_put(&field.owner, &member);
                        }
                        _ => unreachable!(),
                    }
                }
                0xb6..=0xba => {
                    let Some(at) = u2(1) else {
                        return false;
                    };
                    let (call, has_recv) = if op == 0xba {
                        let Ok(descriptor) = file.invoke_dynamic_descriptor(at) else {
                            return false;
                        };
                        (
                            MethodRef {
                                owner: String::new(),
                                name: String::new(),
                                descriptor,
                            },
                            false,
                        )
                    } else {
                        let Ok(call) = file.method_ref(at) else {
                            return false;
                        };
                        (call, matches!(op, 0xb6 | 0xb7 | 0xb9))
                    };
                    let arg_descs = crate::runtime::descriptor_arguments(&call.descriptor);
                    let arg_words: usize = arg_descs.iter().map(|a| words(a)).sum();
                    let raw = pop_words(&mut stack, arg_words + usize::from(has_recv));
                    let mut cursor = 0usize;
                    let recv = if has_recv {
                        cursor = 1;
                        Some(raw[0].clone())
                    } else {
                        None
                    };
                    let mut args = Vec::with_capacity(arg_descs.len());
                    for desc in &arg_descs {
                        args.push(raw[cursor].clone());
                        cursor += words(desc);
                    }
                    let produced = if op != 0xba {
                        self.check_reflective_call(&call, recv.as_ref(), &args)
                    } else {
                        None
                    };
                    let ret = call.descriptor.rsplit(')').next().unwrap_or_default();
                    let ret_words = words(ret);
                    if let Some(slot) = produced {
                        debug_assert_eq!(ret_words, 1);
                        stack.push(slot);
                    } else {
                        push_unknown(&mut stack, ret_words);
                    }
                }
                0xbb => stack.push(Slot::Unknown),
                0xc0 => {
                    // checkcast preserves stack height; keep Unknown conservatively.
                    pop_words(&mut stack, 1);
                    stack.push(Slot::Unknown);
                }
                0xc5 => {
                    let Some(&dims) = code.get(pc + 3) else {
                        return false;
                    };
                    pop_words(&mut stack, usize::from(dims));
                    stack.push(Slot::Unknown);
                }
                0x99..=0xb1 | 0xbf | 0xc6..=0xc9 => {
                    stack.clear();
                }
                _ => match fixed_effect(op) {
                    Some((pops, pushes)) => {
                        pop_words(&mut stack, pops);
                        push_unknown(&mut stack, pushes);
                    }
                    None => stack.clear(),
                },
            }
            pc += len;
        }
        true
    }

    fn check_reflective_call(
        &mut self,
        call: &MethodRef,
        recv: Option<&Slot>,
        args: &[Slot],
    ) -> Option<Slot> {
        let owner = call.owner.as_str();
        let name = call.name.as_str();
        let desc = call.descriptor.as_str();

        // 1. Unsafe (sun.misc.Unsafe & jdk.internal.misc.Unsafe).
        if matches!(owner, "sun/misc/Unsafe" | "jdk/internal/misc/Unsafe") {
            if !matches!(
                name,
                "getUnsafe" | "throwException" | "loadFence" | "storeFence" | "fullFence"
            ) {
                self.stores.any_unsafe = true;
            }
            return None;
        }

        // 2. Netty PlatformDependent unsafe / offset / memory mutators.
        if owner == "io/netty/util/internal/PlatformDependent" {
            if name.starts_with("put")
                || name.starts_with("copyMemory")
                || name.starts_with("setMemory")
                || name.starts_with("getObject")
                || matches!(name, "objectFieldOffset" | "allocateUninitializedArray")
            {
                self.stores.any_unsafe = true;
            }
            return None;
        }

        // 3. java.lang.Class reflective lookups and Class.forName propagation.
        if owner == "java/lang/Class" {
            match (name, desc) {
                (
                    "forName",
                    "(Ljava/lang/String;)Ljava/lang/Class;"
                    | "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;",
                ) => {
                    if let Some(Slot::Str(s)) = args.first() {
                        return Some(Slot::Class(s.replace('.', "/")));
                    }
                    return None;
                }
                ("forName", "(Ljava/lang/Module;Ljava/lang/String;)Ljava/lang/Class;") => {
                    if let Some(Slot::Str(s)) = args.get(1) {
                        return Some(Slot::Class(s.replace('.', "/")));
                    }
                    return None;
                }
                ("getDeclaredFields", "()[Ljava/lang/reflect/Field;") => match recv {
                    Some(Slot::Class(cls)) => self.mark_reflective_owner(cls, false),
                    _ => self.stores.any_reflective = true,
                },
                ("getFields", "()[Ljava/lang/reflect/Field;") => match recv {
                    Some(Slot::Class(cls)) => self.mark_reflective_owner(cls, true),
                    _ => self.stores.any_reflective = true,
                },
                (
                    "getDeclaredField" | "getField",
                    "(Ljava/lang/String;)Ljava/lang/reflect/Field;",
                ) => {
                    let inherited = name == "getField";
                    let cls = slot_class(recv);
                    let field_lit = slot_str(args.first());
                    self.record_reflective_lookup(cls, field_lit, inherited);
                    if cls.is_some() && field_lit.is_some() {
                        return Some(Slot::ResolvedField);
                    }
                }
                ("getDeclaredMethod" | "getMethod", _) => {
                    return Some(Slot::ReflectedTarget(slot_class(recv).map(str::to_owned)));
                }
                ("getDeclaredConstructor" | "getConstructor", _) => {
                    return Some(Slot::ReflectedTarget(slot_class(recv).map(str::to_owned)));
                }
                _ => {}
            }
            return None;
        }

        // 4. java.lang.reflect.{Field, Method, Constructor, Array}.
        if owner == "java/lang/reflect/Field" {
            if name.starts_with("set") && name != "setAccessible" {
                if !matches!(recv, Some(Slot::ResolvedField)) {
                    self.stores.any_reflective = true;
                }
            } else if name == "get" && !matches!(recv, Some(Slot::ResolvedField)) {
                self.mark_array_fields(None);
            }
            return None;
        }
        if owner == "java/lang/reflect/Method" && name == "invoke" {
            match recv {
                Some(Slot::ReflectedTarget(Some(target))) => {
                    self.method_handle_targets.insert(target.clone());
                }
                _ => self.stores.any_reflective = true,
            }
            return None;
        }
        if owner == "java/lang/reflect/Constructor" && name == "newInstance" {
            match recv {
                Some(Slot::ReflectedTarget(Some(target))) => {
                    self.method_handle_targets.insert(target.clone());
                }
                _ => self.stores.any_reflective = true,
            }
            return None;
        }
        if owner == "java/lang/reflect/Array" && name.starts_with("set") {
            self.mark_array_fields(None);
            return None;
        }

        // 5. java.lang.invoke.MethodHandles and MethodHandles$Lookup.
        if owner == "java/lang/invoke/MethodHandles" {
            match name {
                "arrayElementVarHandle" | "arrayElementSetter" => {
                    self.mark_array_fields(slot_class(args.first()));
                }
                "privateLookupIn" => match slot_class(args.first()) {
                    Some(cls) if game_class(cls) || self.fields.contains_key(cls) => {
                        self.mark_reflective_owner(cls, false);
                    }
                    Some(cls) => {
                        self.method_handle_targets.insert(cls.to_owned());
                    }
                    None => self.stores.any_reflective = true,
                },
                "reflectAs" => self.stores.any_reflective = true,
                _ => {}
            }
            return None;
        }
        if owner == "java/lang/invoke/MethodHandles$Lookup" {
            match name {
                "findSetter" | "findStaticSetter" | "findVarHandle" | "findStaticVarHandle" => {
                    // (Class refc, String name, Class type) -> MethodHandle/VarHandle
                    let cls = slot_class(args.first());
                    let field_lit = slot_str(args.get(1));
                    self.record_reflective_lookup(cls, field_lit, true);
                }
                "findGetter" | "findStaticGetter" => {
                    // Getting an array or unknown/object-typed field can expose a mutable array.
                    let scalar = matches!(args.get(2), Some(Slot::PrimitiveType))
                        || matches!(args.get(2), Some(Slot::Class(c)) if c == "java/lang/String");
                    if !scalar {
                        let cls = slot_class(args.first());
                        let field_lit = slot_str(args.get(1));
                        self.record_reflective_lookup(cls, field_lit, true);
                    }
                }
                "unreflectSetter" | "unreflectVarHandle" | "unreflectGetter" => {
                    if !matches!(args.first(), Some(Slot::ResolvedField)) {
                        self.stores.any_reflective = true;
                    }
                }
                "findVirtual" | "findStatic" | "findSpecial" | "findConstructor" => {
                    match slot_class(args.first()) {
                        Some(cls) => {
                            self.method_handle_targets.insert(cls.to_owned());
                        }
                        None => self.stores.any_reflective = true,
                    }
                }
                "bind" | "unreflect" | "unreflectSpecial" | "unreflectConstructor" => {
                    self.stores.any_reflective = true;
                }
                _ => {}
            }
            return None;
        }

        // 6. java.util.concurrent.atomic.Atomic*FieldUpdater.newUpdater.
        if matches!(
            owner,
            "java/util/concurrent/atomic/AtomicReferenceFieldUpdater"
                | "java/util/concurrent/atomic/AtomicIntegerFieldUpdater"
                | "java/util/concurrent/atomic/AtomicLongFieldUpdater"
        ) && name == "newUpdater"
        {
            // AtomicReferenceFieldUpdater: (Class tclass, Class vclass, String fieldName)
            // Atomic{Integer,Long}FieldUpdater: (Class tclass, String fieldName)
            let cls = slot_class(args.first());
            let name_idx = if owner.ends_with("AtomicReferenceFieldUpdater") {
                2
            } else {
                1
            };
            let field_lit = slot_str(args.get(name_idx));
            self.record_reflective_lookup(cls, field_lit, false);
            return None;
        }

        // 7. Reflection helper libraries (commons-lang3/lang FieldUtils, MethodUtils,
        //    ConstructorUtils, beanutils, objenesis, sun/jdk internal reflect).
        if matches!(
            owner,
            "org/apache/commons/lang3/reflect/FieldUtils"
                | "org/apache/commons/lang/reflect/FieldUtils"
        ) {
            self.check_field_utils_call(desc, args);
            return None;
        }
        if owner.starts_with("org/apache/commons/lang3/reflect/")
            || owner.starts_with("org/apache/commons/lang/reflect/")
            || owner.starts_with("org/apache/commons/beanutils/")
            || owner.starts_with("org/objenesis/")
            || owner.starts_with("jdk/internal/reflect/")
            || owner.starts_with("sun/reflect/")
        {
            self.stores.any_reflective = true;
            return None;
        }

        None
    }

    fn check_field_utils_call(&mut self, desc: &str, args: &[Slot]) {
        let arg_descs = crate::runtime::descriptor_arguments(desc);
        match (arg_descs.first().map(String::as_str), arg_descs.get(1).map(String::as_str)) {
            (Some("Ljava/lang/Class;"), Some("Ljava/lang/String;")) => {
                self.record_reflective_lookup(slot_class(args.first()), slot_str(args.get(1)), true);
            }
            (Some("Ljava/lang/Class;"), _) => match slot_class(args.first()) {
                Some(cls) => self.mark_reflective_owner(cls, true),
                None => self.stores.any_reflective = true,
            },
            (Some("Ljava/lang/Object;"), Some("Ljava/lang/String;")) => {
                self.record_reflective_lookup(None, slot_str(args.get(1)), true);
            }
            _ => {
                self.stores.any_reflective = true;
            }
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
        self.inherited_array_reads
            .extend(other.inherited_array_reads);
        self.inherited_reflective.extend(other.inherited_reflective);
        self.method_handle_targets
            .extend(other.method_handle_targets);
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
        for (class, member) in &self.inherited_array_reads {
            for owner in &self.owners[member] {
                if inherits(&self.classes, class, member, owner, 64) {
                    self.stores.reflective.insert(format!("{owner}#{member}"));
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
        for target in &self.method_handle_targets {
            let scanned_non_game = self.classes.contains_key(target)
                && !game_class(target)
                && !self
                    .fields
                    .keys()
                    .any(|owner| inherits_owner(&self.classes, target, owner, 64));
            if !scanned_non_game {
                self.stores.any_reflective = true;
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

#[derive(Clone, Debug)]
enum Slot {
    Unknown,
    WideSecond,
    Str(String),
    Class(String),
    PrimitiveType,
    /// A `java.lang.reflect.Field` already recorded at its resolved `getDeclaredField`/`getField`.
    ResolvedField,
    /// A `java.lang.reflect.Method` or `Constructor` obtained from `Class.get*Method`/`get*Constructor`.
    ReflectedTarget(Option<String>),
}

fn pop_words(stack: &mut Vec<Slot>, count: usize) -> Vec<Slot> {
    if count == 0 {
        return Vec::new();
    }
    if stack.len() >= count {
        stack.split_off(stack.len() - count)
    } else {
        let missing = count - stack.len();
        let mut out = vec![Slot::Unknown; missing];
        out.append(stack);
        out
    }
}

fn push_unknown(stack: &mut Vec<Slot>, words: usize) {
    if words == 1 {
        stack.push(Slot::Unknown);
    } else if words == 2 {
        stack.push(Slot::Unknown);
        stack.push(Slot::WideSecond);
    }
}

fn slot_str(slot: Option<&Slot>) -> Option<&str> {
    match slot {
        Some(Slot::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn slot_class(slot: Option<&Slot>) -> Option<&str> {
    match slot {
        Some(Slot::Class(c)) => Some(c.as_str()),
        _ => None,
    }
}

fn pool_class_name(file: &ClassFile, at: u16) -> Option<String> {
    match file.pool.get(usize::from(at)) {
        Some(Cp::Class(name)) => match file.pool.get(usize::from(*name)) {
            Some(Cp::Utf8(s)) => Some(s.to_string()),
            _ => None,
        },
        _ => None,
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

#[cfg(test)]
#[path = "field_stores_tests.rs"]
mod tests;
