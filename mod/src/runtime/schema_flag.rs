//! Which static initializers of a pack turn `SharedConstants.CHECK_DATA_FIXER_SCHEMA` off for
//! their own registrations and put back the value they found.
//!
//! The 26.3 field (javap of the server and client jars, identical in both) is a plain
//! `public static boolean`. Its only store in the game is `iconst_1; putstatic` in
//! `SharedConstants.<clinit>`, so a launch starts with it on. Its only reader is
//! `Util.fetchChoiceType`, which answers null at once while it is off and otherwise looks the
//! type up in the data fixers, logging an error for a type they do not know. A store therefore
//! does nothing by itself, and once the old value is back nothing of it is left.
//!
//! Mods that register entity types use that to skip the lookup:
//!
//! ```text
//! getstatic FLAG; putstatic Own.saved; iconst_0; putstatic FLAG; ...; getstatic Own.saved; putstatic FLAG
//! ```
//!
//! The bridge (`decaf-hotspot` `bridge/schema_flag.rs`) accepts stores only from a class this
//! scan recognises, and only in a pack where no other class can touch the field. Every class of
//! every jar on the mod class path is read twice, the second time only when the first found an
//! initializer:
//!
//! * [`SchemaScan`]: a class that names the field must be loaded from its own entry, be no Mixin
//!   and no Mixin's target, and name the field only in a `<clinit>` that is exactly the sequence
//!   above: straight-line code without handlers, one load and two stores of the field, and one
//!   store of `saved`, a static boolean the class declares itself.
//! * [`SavedScan`]: no other class may name `saved`, which can be public. So the value put back
//!   is the one the initializer read, whatever the rest of the pack does.
//!
//! One class that fails a rule fails the whole pack: its store could run at any time, so no
//! answer about the field would be sure. What no scan of classes sees is what `array_alias`
//! states for itself: `Unsafe`, JNI and classes generated at run time. (The bridge checks the
//! storing class again, and reflection on a game class's field refuses.)
use crate::runtime::graph_mixins::holds;
use crate::runtime::reference_identity::{instruction_length, successors};
use crate::runtime::{Annotation, ClassFile, Cp, MethodRef};
use std::collections::{BTreeMap, BTreeSet};

/// The class that declares [`SCHEMA_FLAG`].
pub const SCHEMA_FLAG_OWNER: &str = "net/minecraft/SharedConstants";
/// The field's name; its type is `Z`.
pub const SCHEMA_FLAG: &str = "CHECK_DATA_FIXER_SCHEMA";

const MIXIN: &str = "Lorg/spongepowered/asm/mixin/Mixin;";
const MAGIC: [u8; 4] = [0xca, 0xfe, 0xba, 0xbe];

const ICONST_0: u8 = 0x03;
const RETURN: u8 = 0xb1;
const GETSTATIC: u8 = 0xb2;
const PUTSTATIC: u8 = 0xb3;
const PUTFIELD: u8 = 0xb5;

/// The first pass: every class that names the field, and every Mixin's targets.
#[derive(Debug, Default)]
pub struct SchemaScan {
    /// Class → the field it saves the value in.
    found: BTreeMap<String, String>,
    /// Every class some Mixin of the pack targets.
    mixed: BTreeSet<String>,
    broken: Option<String>,
}

impl SchemaScan {
    /// One `.class` entry of a jar. Bytes without the class file magic define no class.
    pub fn add(&mut self, entry: &str, bytes: &[u8]) {
        if self.broken.is_some() || !bytes.starts_with(&MAGIC) {
            return;
        }
        // The pool stores ASCII text as it is, so a class that names the field holds its bytes.
        let names = holds(bytes, SCHEMA_FLAG.as_bytes());
        if !names && !holds(bytes, MIXIN.as_bytes()) {
            return;
        }
        let Ok((file, warnings)) = ClassFile::parse_with_warnings(bytes) else {
            return self.fail(format!("unreadable class {entry}"));
        };
        let mixin = mixin_annotation(&file);
        if let Some(mixin) = mixin {
            self.mixed.extend(crate::runtime::mixin_target_owners(mixin));
        } else if !warnings.is_empty() {
            // Its annotations could not be read, so it may be a Mixin of any target.
            return self.fail(format!("unreadable annotations in {entry}"));
        }
        if !names {
            return;
        }
        if mixin.is_some() {
            return self.fail(format!("{} is a mixin that names the field", file.name));
        }
        // A multi-release version of a class, or a class the loader finds under another name.
        if entry.strip_suffix(".class") != Some(file.name.as_str()) {
            return self.fail(format!("{} is not at its own path: {entry}", file.name));
        }
        match saved_field(&file) {
            Ok(saved) => {
                if self.found.insert(file.name.clone(), saved).is_some() {
                    self.fail(format!("the pack holds {} twice", file.name));
                }
            }
            Err(why) => self.fail(format!("{}: {why}", file.name)),
        }
    }

    /// Join another worker's part of the scan.
    pub fn merge(&mut self, other: Self) {
        self.mixed.extend(other.mixed);
        for (class, saved) in other.found {
            if self.found.contains_key(&class) {
                self.fail(format!("the pack holds {class} twice"));
            }
            self.found.insert(class, saved);
        }
        if let Some(why) = other.broken {
            self.fail(why);
        }
    }

    /// The second pass, once every class of the pack was added.
    pub fn finish(self) -> Result<SavedScan, String> {
        if let Some(why) = self.broken {
            return Err(why);
        }
        if let Some(class) = self.found.keys().find(|class| self.mixed.contains(*class)) {
            return Err(format!("a mixin targets {class}"));
        }
        Ok(SavedScan {
            found: self.found,
            broken: None,
        })
    }

    fn fail(&mut self, why: String) {
        self.broken.get_or_insert(why);
    }
}

/// The second pass: whether any other class names a field one of the initializers saves in.
#[derive(Debug, Clone)]
pub struct SavedScan {
    found: BTreeMap<String, String>,
    broken: Option<String>,
}

impl SavedScan {
    /// Whether the first pass found no initializer, so that there is nothing to scan for.
    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }

    /// One `.class` entry of a jar, as for [`SchemaScan::add`].
    pub fn add(&mut self, entry: &str, bytes: &[u8]) {
        if self.broken.is_some()
            || !bytes.starts_with(&MAGIC)
            || !self
                .found
                .values()
                .any(|saved| holds(bytes, saved.as_bytes()))
        {
            return;
        }
        let Ok(file) = ClassFile::parse(bytes) else {
            return self.fail(format!("unreadable class {entry}"));
        };
        // The first pass read the initializers' own classes, each of them once.
        if self.found.contains_key(&file.name) {
            return;
        }
        let saved = |name: &str| self.found.values().any(|saved| saved == name);
        let named = file
            .pool
            .iter()
            .any(|entry| matches!(entry, Cp::Utf8(text) if saved(text.as_str())));
        if !named {
            return;
        }
        // A `@Shadow` or an `@Accessor` may reach the field without a reference to its class.
        if mixin_annotation(&file).is_some() {
            return self.fail(format!("{} is a mixin that names a saved value", file.name));
        }
        let other = references(&file)
            .into_iter()
            // Its own declared field is found first (JVMS 5.4.3.2), whatever it inherits.
            .any(|field| {
                field.descriptor == "Z"
                    && saved(&field.name)
                    && !(field.owner == file.name && declares(&file, &field.name).is_some())
            });
        if other || strings(&file).any(saved) {
            self.fail(format!("{} names a saved value", file.name));
        }
    }

    /// Join another worker's part of the scan.
    pub fn merge(&mut self, other: Self) {
        if let Some(why) = other.broken {
            self.fail(why);
        }
    }

    /// The classes whose initializer clears the field and puts it back, once every class of the
    /// pack was added.
    pub fn finish(self) -> Result<BTreeSet<String>, String> {
        match self.broken {
            Some(why) => Err(why),
            None => Ok(self.found.into_keys().collect()),
        }
    }

    fn fail(&mut self, why: String) {
        self.broken.get_or_insert(why);
    }
}

fn mixin_annotation(file: &ClassFile) -> Option<&Annotation> {
    file.annotations
        .iter()
        .find(|a| a.descriptor.as_str() == MIXIN)
}

/// Every field the class's pool names, a method handle's included. (An entry that cannot be
/// resolved makes the class unloadable, so it reaches nothing.)
fn references(file: &ClassFile) -> Vec<MethodRef> {
    // The pool first: a full one ends before the index would overflow.
    file.pool
        .iter()
        .zip(0u16..)
        .filter(|(entry, _)| matches!(entry, Cp::FieldRef { .. }))
        .filter_map(|(_, index)| file.field_ref(index).ok())
        .collect()
}

/// Every string constant of the class.
fn strings(file: &ClassFile) -> impl Iterator<Item = &str> {
    let pool = &file.pool;
    pool.iter().filter_map(move |entry| match entry {
        Cp::String(text) => match pool.get(usize::from(*text)) {
            Some(Cp::Utf8(text)) => Some(text.as_str()),
            _ => None,
        },
        _ => None,
    })
}

/// The access flags of the class's own `name` field of type `Z`.
fn declares(file: &ClassFile, name: &str) -> Option<u16> {
    file.fields
        .iter()
        .find(|f| f.name == name && f.descriptor == "Z")
        .map(|f| f.access)
}

/// One instruction: its opcode and, for the four field instructions, the field.
type Step = (u8, Option<MethodRef>);

fn steps(file: &ClassFile, code: &[u8]) -> Option<Vec<Step>> {
    let mut steps = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        let op = code[pc];
        let field = match op {
            GETSTATIC..=PUTFIELD => {
                let index = u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]);
                Some(file.field_ref(index).ok()?)
            }
            _ => None,
        };
        steps.push((op, field));
        pc += instruction_length(code, pc)?;
    }
    Some(steps)
}

/// Whether every instruction runs once, in order, up to the only `return`.
fn straight(code: &[u8]) -> bool {
    let mut pc = 0;
    while let Some(length) = instruction_length(code, pc) {
        let next = pc + length;
        if next == code.len() {
            return code[pc] == RETURN;
        }
        if successors(code, pc) != Some(vec![next]) {
            return false;
        }
        pc = next;
    }
    false
}

/// The static field `file`'s initializer saves the flag in (module docs), or the first rule the
/// class breaks.
fn saved_field(file: &ClassFile) -> Result<String, String> {
    let texts = file.pool.iter().filter_map(|entry| match entry {
        Cp::Utf8(text) => Some(text.as_str()),
        _ => None,
    });
    for text in texts {
        if text.contains(SCHEMA_FLAG) && text != SCHEMA_FLAG {
            return Err("names the field in another text".into());
        }
    }
    if strings(file).any(|text| text == SCHEMA_FLAG) {
        return Err("names the field in a string".into());
    }
    let is_flag = |field: &MethodRef| field.name == SCHEMA_FLAG;
    if references(file).iter().any(|field| {
        is_flag(field) && (field.owner != SCHEMA_FLAG_OWNER || field.descriptor != "Z")
    }) {
        return Err("names a field of that name elsewhere".into());
    }

    let method = file
        .method("<clinit>", "()V")
        .ok_or("has no static initializer")?;
    let code = method.code.as_deref().ok_or("has no initializer code")?;
    if !file
        .exception_handlers("<clinit>", "()V")
        .map_err(|e| format!("unreadable handlers: {e}"))?
        .is_empty()
    {
        return Err("its initializer has exception handlers".into());
    }
    if !straight(code) {
        return Err("its initializer branches".into());
    }
    let own = steps(file, code).ok_or("unreadable initializer")?;
    let uses: Vec<usize> = (0..own.len())
        .filter(|&at| own[at].1.as_ref().is_some_and(is_flag))
        .collect();
    let &[load, clear, restore] = uses.as_slice() else {
        return Err("its initializer does not save, clear and restore the field once".into());
    };
    let in_order = own[load].0 == GETSTATIC
        && clear == load + 3
        && own[load + 1].0 == PUTSTATIC
        && own[load + 2].0 == ICONST_0
        && own[clear].0 == PUTSTATIC
        && restore > clear + 1
        && own[restore - 1].0 == GETSTATIC
        && own[restore].0 == PUTSTATIC
        && own[load + 1].1 == own[restore - 1].1;
    let saved = own[load + 1].1.clone().filter(|_| in_order);
    let Some(saved) = saved else {
        return Err("its initializer does not save, clear and restore the field once".into());
    };
    // The second pass searches for the name's bytes, which the pool stores as they are for ASCII.
    if saved.owner != file.name
        || saved.descriptor != "Z"
        || !saved.name.is_ascii()
        || declares(file, &saved.name).is_none_or(|access| access & 0x0008 == 0)
    {
        return Err("it saves the value outside its own static fields".into());
    }

    // Nothing else in the class: neither the field, nor another store of the saved value.
    let (mut flags, mut stores) = (0, 0);
    for method in &file.methods {
        let Some(code) = method.code.as_deref() else {
            continue;
        };
        for (op, field) in steps(file, code).ok_or("unreadable code")? {
            let Some(field) = field else { continue };
            flags += usize::from(is_flag(&field));
            stores += usize::from(field.name == saved.name && matches!(op, PUTSTATIC | PUTFIELD));
        }
    }
    if flags != 3 {
        return Err("uses the field outside its initializer".into());
    }
    if stores != 1 {
        return Err("stores the saved value again".into());
    }
    // A handle on either could store it from anywhere.
    for entry in &file.pool {
        if let Cp::MethodHandle {
            reference_index, ..
        } = entry
            && let Ok(field) = file.field_ref(*reference_index)
            && (is_flag(&field) || field.name == saved.name)
        {
            return Err(format!("takes a method handle on {}", field.name));
        }
    }
    if strings(file).any(|text| text == saved.name) {
        return Err("names the saved value in a string".into());
    }
    Ok(saved.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac;

    const GAME: (&str, &str) = (
        "net/minecraft/SharedConstants.java",
        "package net.minecraft; public class SharedConstants { \
         public static boolean CHECK_DATA_FIXER_SCHEMA = true; public static boolean OTHER; }",
    );
    /// The shape Friends & Foes 5.0.6 has, with its public saved value.
    const TYPES: (&str, &str) = (
        "demo/Types.java",
        "package demo; import net.minecraft.SharedConstants; public class Types { \
         public static boolean previous; static int work; static { work = 1; \
         previous = SharedConstants.CHECK_DATA_FIXER_SCHEMA; \
         SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; work += 2; \
         SharedConstants.CHECK_DATA_FIXER_SCHEMA = previous; } \
         static boolean seen() { return previous; } }",
    );

    /// The verdict on a pack of `sources`, each class at its own path; `None` without a javac.
    fn judge(name: &str, sources: &[(&str, &str)]) -> Option<Result<BTreeSet<String>, String>> {
        let mut all = vec![GAME];
        all.extend_from_slice(sources);
        let classes = javac(name, &all)?;
        let pack: Vec<(String, Vec<u8>)> = classes
            .into_iter()
            // The game and Mixin are not jars of the pack.
            .filter(|(class, _)| !class.starts_with("net/minecraft/") && !class.starts_with("org/"))
            .map(|(class, bytes)| (format!("{class}.class"), bytes))
            .collect();
        Some(verdict(&pack))
    }

    /// Both passes, each split over two workers.
    fn verdict(pack: &[(String, Vec<u8>)]) -> Result<BTreeSet<String>, String> {
        let (left, right) = pack.split_at(pack.len() / 2);
        let part = |entries: &[(String, Vec<u8>)]| {
            let mut scan = SchemaScan::default();
            for (entry, bytes) in entries {
                scan.add(entry, bytes);
            }
            scan
        };
        let mut scan = part(left);
        scan.merge(part(right));
        let whole = scan.finish()?;
        let part = |entries: &[(String, Vec<u8>)]| {
            let mut scan = whole.clone();
            for (entry, bytes) in entries {
                scan.add(entry, bytes);
            }
            scan
        };
        let mut scan = part(left);
        scan.merge(part(right));
        scan.finish()
    }

    /// `Types` with another initializer body or member list.
    fn types(body: &str) -> String {
        format!(
            "package demo; import net.minecraft.SharedConstants; public class Types {{ {body} }}"
        )
    }

    #[test]
    fn a_saved_cleared_and_restored_flag_is_recognised() {
        let Some(found) = judge("schema-types", &[TYPES]) else {
            return;
        };
        assert_eq!(found, Ok(BTreeSet::from(["demo/Types".to_owned()])));
        // Two such mods use the same name for their own saved value, and a class that has
        // nothing to do with either may as well.
        let second = TYPES.1.replace("class Types", "class More");
        let found = judge(
            "schema-two",
            &[
                TYPES,
                ("demo/More.java", &second),
                (
                    "demo/Own.java",
                    "package demo; public class Own { boolean previous; void f() { previous = true; } }",
                ),
                (
                    "demo/Plain.java",
                    "package demo; public class Plain { static boolean b = net.minecraft.SharedConstants.OTHER; }",
                ),
            ],
        );
        assert_eq!(
            found,
            Some(Ok(BTreeSet::from([
                "demo/More".to_owned(),
                "demo/Types".to_owned()
            ])))
        );
        assert_eq!(judge("schema-none", &[]), Some(Ok(BTreeSet::new())));
    }

    /// Every other shape of the one class: nothing in the pack may store the field then.
    #[test]
    fn any_other_use_of_the_flag_disqualifies_the_pack() {
        const SAVE: &str = "static boolean previous; static { \
             previous = SharedConstants.CHECK_DATA_FIXER_SCHEMA; \
             SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; ";
        const BACK: &str = "SharedConstants.CHECK_DATA_FIXER_SCHEMA = previous; } ";
        let once = "does not save, clear and restore the field once";
        for (name, body, why) in [
            (
                "permanent",
                "static { SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; }".to_owned(),
                once,
            ),
            (
                "read",
                "static boolean b = SharedConstants.CHECK_DATA_FIXER_SCHEMA;".to_owned(),
                once,
            ),
            // Puts back what it assumes, not what it found.
            (
                "constant",
                format!("{SAVE} SharedConstants.CHECK_DATA_FIXER_SCHEMA = true; }}"),
                once,
            ),
            (
                "inverted",
                format!("{SAVE} SharedConstants.CHECK_DATA_FIXER_SCHEMA = !previous; }}"),
                "branches",
            ),
            ("unrestored", format!("{SAVE} }}"), once),
            (
                "sets",
                "static boolean previous; static { \
                 previous = SharedConstants.CHECK_DATA_FIXER_SCHEMA; \
                 SharedConstants.CHECK_DATA_FIXER_SCHEMA = true; \
                 SharedConstants.CHECK_DATA_FIXER_SCHEMA = previous; }"
                    .to_owned(),
                once,
            ),
            (
                "local",
                "static { boolean was = SharedConstants.CHECK_DATA_FIXER_SCHEMA; \
                 SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; \
                 SharedConstants.CHECK_DATA_FIXER_SCHEMA = was; }"
                    .to_owned(),
                once,
            ),
            (
                "branch",
                format!("static int n; {SAVE} if (n == 0) n = 1; {BACK}"),
                "branches",
            ),
            (
                "handler",
                format!("static int n; {SAVE} try {{ n = 1; }} finally {{ n = 2; }} {BACK}"),
                "exception handlers",
            ),
            (
                "again",
                format!("{SAVE} previous = true; {BACK}"),
                "stores the saved value again",
            ),
            (
                "setter",
                format!("{SAVE} {BACK} static void set(boolean b) {{ previous = b; }}"),
                "stores the saved value again",
            ),
            (
                "outside",
                format!(
                    "{SAVE} {BACK} static boolean now() {{ return SharedConstants.CHECK_DATA_FIXER_SCHEMA; }}"
                ),
                "outside its initializer",
            ),
            (
                "elsewhere",
                "static class Keep { static boolean previous; } static { \
                 Keep.previous = SharedConstants.CHECK_DATA_FIXER_SCHEMA; \
                 SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; \
                 SharedConstants.CHECK_DATA_FIXER_SCHEMA = Keep.previous; }"
                    .to_owned(),
                "outside its own static fields",
            ),
            (
                "string",
                format!(
                    "{SAVE} {BACK} static String s() {{ return \"CHECK_DATA_FIXER_SCHEMA\"; }}"
                ),
                "in a string",
            ),
            (
                "accessor",
                format!(
                    "{SAVE} {BACK} static String s() {{ return \"$decaf$put$CHECK_DATA_FIXER_SCHEMA\"; }}"
                ),
                "in another text",
            ),
            (
                "saved-string",
                format!("{SAVE} {BACK} static String s() {{ return \"previous\"; }}"),
                "names the saved value in a string",
            ),
        ] {
            let source = types(&body);
            let Some(found) = judge(name, &[("demo/Types.java", &source)]) else {
                return;
            };
            let error = found.expect_err(name);
            assert!(error.contains(why), "{name}: {error}");
        }
    }

    /// The initializer is as it must be, but something else in the pack reaches the field or the
    /// saved value. That class never has to run.
    #[test]
    fn another_class_that_reaches_the_flag_or_the_saved_value_disqualifies_the_pack() {
        const MIXIN_IMPORT: &str = "package demo; import org.spongepowered.asm.mixin.*; ";
        for (class, source, why) in [
            (
                "Writer",
                "package demo; public class Writer { static void f() { \
                 net.minecraft.SharedConstants.CHECK_DATA_FIXER_SCHEMA = false; } }"
                    .to_owned(),
                "demo/Writer: has no static initializer",
            ),
            (
                "Reflects",
                "package demo; public class Reflects { static final String F = \"CHECK_DATA_FIXER_SCHEMA\"; \
                 static { System.out.println(F); } }"
                    .to_owned(),
                "in a string",
            ),
            (
                "Stores",
                "package demo; public class Stores { static void f() { Types.previous = false; } }"
                    .to_owned(),
                "demo/Stores names a saved value",
            ),
            // Resolved to the inherited field.
            (
                "Child",
                "package demo; public class Child extends Types { static class In { static void f() { Child.previous = false; } } }"
                    .to_owned(),
                "names a saved value",
            ),
            (
                "Text",
                "package demo; public class Text { static String f() { return \"previous\"; } }"
                    .to_owned(),
                "demo/Text names a saved value",
            ),
            (
                "FlagMixin",
                format!(
                    "{MIXIN_IMPORT} @Mixin(net.minecraft.SharedConstants.class) public class FlagMixin {{ \
                     @Shadow static boolean CHECK_DATA_FIXER_SCHEMA; }}"
                ),
                "is a mixin that names the field",
            ),
            (
                "TypesMixin",
                format!("{MIXIN_IMPORT} @Mixin(Types.class) public class TypesMixin {{}}"),
                "a mixin targets demo/Types",
            ),
            (
                "NamedMixin",
                format!(
                    "{MIXIN_IMPORT} @Mixin(targets = \"demo.Types\") public class NamedMixin {{}}"
                ),
                "a mixin targets demo/Types",
            ),
            (
                "SavedMixin",
                format!(
                    "{MIXIN_IMPORT} @Mixin(net.minecraft.Target.class) public class SavedMixin {{ \
                     @Shadow static boolean previous; }}"
                ),
                "is a mixin that names a saved value",
            ),
        ] {
            let path = format!("demo/{class}.java");
            let Some(found) = judge(class, &[TYPES, (&path, &source)]) else {
                return;
            };
            let error = found.expect_err(class);
            assert!(error.contains(why), "{class}: {error}");
        }
    }

    /// Which copy of a class the loader takes must not matter, and an unreadable class may be
    /// anything.
    #[test]
    fn a_second_copy_or_an_unread_class_disqualifies_the_pack() {
        let Some(mut classes) = javac("schema-copies", &[GAME, TYPES]) else {
            return;
        };
        let bytes = classes.remove("demo/Types").unwrap();
        let own = ("demo/Types.class".to_owned(), bytes.clone());
        assert!(verdict(std::slice::from_ref(&own)).is_ok());
        let versioned = "META-INF/versions/21/demo/Types.class".to_owned();
        // Cut inside the constant pool, right after the field's name.
        let name = SCHEMA_FLAG.as_bytes();
        let at = bytes.windows(name.len()).position(|w| w == name).unwrap();
        let cut = bytes[..at + name.len()].to_vec();
        for (other, why) in [
            (own.clone(), "twice"),
            ((versioned, bytes), "is not at its own path"),
            (("demo/Cut.class".to_owned(), cut), "unreadable class"),
        ] {
            let error = verdict(&[own.clone(), other]).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        // Not a class file, whatever it says.
        let text = (
            "demo/Text.class".to_owned(),
            SCHEMA_FLAG.as_bytes().to_vec(),
        );
        assert!(verdict(&[own, text]).is_ok());
    }
}
