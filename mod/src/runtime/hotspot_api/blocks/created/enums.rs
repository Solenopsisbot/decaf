//! Validate EnumProperty factories. For mod classes only concrete linked
//! Java enums with a plain values() clone and a pure serialization method
//! qualify. HotSpot reads the actual ordered values outside the bridge lock.
use super::*;

const DIRECTION: &str = "net/minecraft/core/Direction";
const HALF: &str = "net/minecraft/world/level/block/state/properties/DoubleBlockHalf";

// DyeColor.values() and getSerializedName() captured on the 26.3 server
// under JDK 25. Verify the whole live shim universe before admitting a row.
const DYE: &str = "net/minecraft/world/item/DyeColor";
const DYES: [(&str, &str); 16] = [
    ("WHITE", "white"),
    ("ORANGE", "orange"),
    ("MAGENTA", "magenta"),
    ("LIGHT_BLUE", "light_blue"),
    ("YELLOW", "yellow"),
    ("LIME", "lime"),
    ("PINK", "pink"),
    ("GRAY", "gray"),
    ("LIGHT_GRAY", "light_gray"),
    ("CYAN", "cyan"),
    ("PURPLE", "purple"),
    ("BLUE", "blue"),
    ("BROWN", "brown"),
    ("GREEN", "green"),
    ("RED", "red"),
    ("BLACK", "black"),
];

enum Source {
    Dye,
    Linked(Arc<JarBytes>),
    Captured(&'static str),
}

const REPRESENTABLE: &str = "net/minecraft/util/StringRepresentable";
const STRING: &str = "Ljava/lang/String;";
const ARRAY_FACTORY: &str = "(Ljava/lang/String;Ljava/lang/Class;[Ljava/lang/Enum;)Lnet/minecraft/world/level/block/state/properties/EnumProperty;";
const FACTORY: &str = "(Ljava/lang/String;Ljava/lang/Class;)Lnet/minecraft/world/level/block/state/properties/EnumProperty;";

/// The plan carries no guessed enum constants. The bridge supplies actual
/// objects, names and order from the same session when completing it.
pub struct EnumPlan {
    session: u64,
    name: String,
    class: String,
    source: Source,
    size: usize,
}

fn simple_body<'a>(class: &'a ClassFile, name: &str, desc: &str, access: u16) -> Option<&'a [u8]> {
    let method = class
        .methods
        .iter()
        .find(|m| m.name == name && m.descriptor == desc)?;
    if method.access != access || !class.exception_handlers(name, desc).ok()?.is_empty() {
        return None;
    }
    method.code.as_deref()
}

fn plain_values(class: &ClassFile) -> Option<()> {
    let array = format!("[L{};", class.name);
    let mut code = simple_body(class, "values", &format!("(){array}"), 0x09)?;
    let field = class.field_ref_cached(index(&mut code, 0xb2)?).ok()?;
    let clone = &class.method_site(index(&mut code, 0xb6)?).ok()?.method;
    let target = class_name(&class.pool, index(&mut code, 0xc0)?).ok()?;
    (code == [0xb0]
        && field.owner == class.name
        && field.descriptor == array
        && class
            .fields
            .iter()
            .any(|f| f.name == field.name && f.descriptor == array && f.access == 0x101a)
        && clone.owner == array
        && clone.name == "clone"
        && clone.descriptor == "()Ljava/lang/Object;"
        && target == array)
        .then_some(())
}

/// Whether an enum constant's label field keeps what its constructor stored. `private final`
/// does. So does a plain `private` one that only the enum's own `<init>` writes: that is what
/// the JVM enforces for `final` (JVMS 6.5 putfield), here read off the bytecode of every class
/// that may access the field, the enum's nest (JVMS 5.4.4). `nestmate` answers the class files
/// the game runs unmixed.
fn settled_label<'a>(
    class: &ClassFile,
    field: &MethodRef,
    nestmate: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> Option<()> {
    let label = class
        .fields
        .iter()
        .find(|f| f.name == field.name && f.descriptor == field.descriptor)?;
    match label.access {
        0x12 => return Some(()),
        0x02 => {}
        _ => return None,
    }
    writes_only_at_construction(class, field, true)?;
    let nest = crate::runtime::field_access::nest_host_attribute(class).ok()?;
    let host = match &nest {
        Some(host) => nestmate(host)?,
        None => class,
    };
    if host.name != class.name {
        writes_only_at_construction(host, field, false)?;
    }
    for member in crate::runtime::field_access::nest_members(host).ok()? {
        if member != class.name {
            writes_only_at_construction(nestmate(&member)?, field, false)?;
        }
    }
    Some(())
}

/// No `putfield` of `field` in `class`, and no handle for one, outside the
/// `<init>`s of its own class (`own`).
fn writes_only_at_construction(class: &ClassFile, field: &MethodRef, own: bool) -> Option<()> {
    const PUT_FIELD_HANDLE: u8 = 3;
    if !class.meta.reparsable
        || class.pool.iter().any(|entry| {
            matches!(entry, crate::runtime::Cp::MethodHandle { reference_kind, .. }
                if *reference_kind == PUT_FIELD_HANDLE)
        })
    {
        return None;
    }
    for method in &class.methods {
        if own && method.name == "<init>" {
            continue;
        }
        let Some(code) = method.code.as_deref() else {
            continue;
        };
        let mut pc = 0;
        while pc < code.len() {
            if code[pc] == 0xb5 {
                let at = code.get(pc + 1..pc + 3)?;
                let written = class
                    .field_ref_cached(u16::from_be_bytes([at[0], at[1]]))
                    .ok()?;
                if written == field {
                    return None;
                }
            }
            pc += crate::runtime::reference_identity::instruction_length(code, pc)?;
        }
    }
    Some(())
}

fn pure_name<'a>(
    class: &ClassFile,
    nestmate: &dyn Fn(&str) -> Option<&'a ClassFile>,
) -> Option<()> {
    let body = simple_body(class, "getSerializedName", "()Ljava/lang/String;", 1)?;
    let mut code = body.strip_prefix(&[0x2a])?;
    if code.first() == Some(&0xb4) {
        let field = class.field_ref_cached(index(&mut code, 0xb4)?).ok()?;
        if code != [0xb0] || field.owner != class.name || field.descriptor != STRING {
            return None;
        }
        return settled_label(class, field, nestmate);
    }
    let name = &class.method_site(index(&mut code, 0xb6)?).ok()?.method;
    let root = class.field_ref_cached(index(&mut code, 0xb2)?).ok()?;
    let lower = &class.method_site(index(&mut code, 0xb6)?).ok()?.method;
    (code == [0xb0]
        && name.owner == class.name
        && name.name == "name"
        && name.descriptor == "()Ljava/lang/String;"
        && root.owner == "java/util/Locale"
        && root.name == "ROOT"
        && root.descriptor == "Ljava/util/Locale;"
        && lower.owner == "java/lang/String"
        && lower.name == "toLowerCase"
        && lower.descriptor == "(Ljava/util/Locale;)Ljava/lang/String;")
        .then_some(())
}

impl HostContext<'_, '_> {
    pub fn enum_property_plan(
        &self,
        session: u64,
        member: &MethodRef,
        args: &[Value],
    ) -> Option<EnumPlan> {
        let [Value::Ref(Some(name)), Value::Host(literal), tail @ ..] = args else {
            return None;
        };
        match (member.descriptor.as_str(), tail) {
            (FACTORY, []) => {}
            (ARRAY_FACTORY, [Value::Host(array)])
                if array.kind() == HostKind::Array
                    && array.key().split_once('#')?.0 == format!("[L{};", literal.key()) => {}
            _ => return None,
        }
        if member.owner != ENUM
            || member.name != "create"
            || !valid_name(name)
            || literal.kind() != HostKind::Class
        {
            return None;
        }
        let owner = literal.key();
        let owner_mixins_ok = if owner == DIRECTION {
            !self.property_value_class_mixed(DIRECTION)
        } else {
            self.state_mixins_verified(owner)
        };
        if !owner_mixins_ok
            || self.runtime.mixed_for_proof(REPRESENTABLE)
            || !self.runtime.host.pack_mixin_configs(owner).is_empty()
            || !self
                .runtime
                .host
                .pack_mixin_configs(REPRESENTABLE)
                .is_empty()
        {
            return None;
        }
        if let Some(field) = match (owner, member.descriptor.as_str()) {
            (DIRECTION, ARRAY_FACTORY) => Some("FACING"),
            (HALF, FACTORY) => Some("DOUBLE_BLOCK_HALF"),
            _ => None,
        } {
            if self.runtime.linked.get(owner).is_some()
                || vanilla_block_state_properties::enum_property_class(field)? != owner
            {
                return None;
            }
            return Some(EnumPlan {
                session,
                name: name.clone(),
                class: owner.to_owned(),
                source: Source::Captured(field),
                size: game_enum_constants(owner)?.len(),
            });
        }
        if owner == DYE && member.descriptor == FACTORY && self.runtime.linked.get(owner).is_none()
        {
            return Some(EnumPlan {
                session,
                name: name.clone(),
                class: owner.to_owned(),
                source: Source::Dye,
                size: DYES.len(),
            });
        }
        if owner.starts_with("net/minecraft/") || owner.starts_with("java/") {
            return None;
        }
        let class = self.runtime.linked.get(owner)?;
        if !class.meta.reparsable
            || class.name != owner
            || class.super_name != "java/lang/Enum"
            || class.meta.access_flags != Some(0x4031)
            || class.meta.interfaces != [REPRESENTABLE]
        {
            return None;
        }
        let desc = format!("L{owner};");
        let size = class
            .fields
            .iter()
            .filter(|f| f.access == 0x4019 && f.descriptor == desc)
            .count();
        if !(2..=32).contains(&size) {
            return None;
        }
        plain_values(class)?;
        pure_name(class, &|name| {
            (!self.runtime.mixed_for_proof(name)
                && self.runtime.host.pack_mixin_configs(name).is_empty())
            .then(|| self.runtime.linked.get(name))?
        })?;
        Some(EnumPlan {
            session,
            name: name.clone(),
            class: owner.to_owned(),
            source: Source::Linked(Arc::clone(&class.raw)),
            size,
        })
    }
}

impl EnumPlan {
    /// The JVM loader must have defined this enum from the very
    /// class file whose serialization and values methods were checked.
    pub fn source(&self) -> Option<&[u8]> {
        match &self.source {
            Source::Linked(bytes) => Some(bytes.bytes()),
            Source::Dye | Source::Captured(_) => None,
        }
    }

    pub fn captured_class(&self) -> Option<&str> {
        self.captured().then_some(&self.class)
    }

    pub fn captured(&self) -> bool {
        matches!(self.source, Source::Dye | Source::Captured(_))
    }

    pub fn accepts_length(&self, len: usize) -> bool {
        len == self.size
            || (matches!(self.source, Source::Captured("FACING")) && (2..self.size).contains(&len))
    }

    /// No declaration-order guess from the property table. The array gives
    /// the requested order, the enum metadata proves membership, and the
    /// independent serialization capture supplies each property's spelling.
    fn captured_values(&self, field: &'static str, constants: &[(Value, String)]) -> Option<Value> {
        let mut suffix = game_enum_constants(&self.class)?.iter();
        let mut values = Vec::with_capacity(constants.len());
        for (value, name) in constants {
            let Value::Ref(Some(marker)) = value else {
                return None;
            };
            if *marker != format!("enum/{}/{}", self.class, name)
                || !suffix.any(|candidate| *candidate == name.as_str())
            {
                return None;
            }
            values.push(vanilla_block_state_properties::enum_serialized_name(
                field, marker,
            )?);
        }
        Some(Value::Host(HostRef::new_property(Created {
            session: self.session,
            name: self.name.clone(),
            kind: "enum",
            values,
            constants: Vec::new(),
            captured: Some(field),
            dye: false,
        })))
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// The JVM constants stay reachable from the defining enum. Store only
    /// their bridge handles, never a spelling of their names.
    pub fn finish(&self, session: u64, constants: &[(Value, String)]) -> Option<Value> {
        if session != self.session || !self.accepts_length(constants.len()) {
            return None;
        }
        if let Source::Captured(field) = self.source {
            return self.captured_values(field, constants);
        }
        let mut handles: Vec<HostRef> = Vec::with_capacity(self.size);
        let mut names = Vec::with_capacity(self.size);
        for (value, label) in constants {
            let spelling;
            let serialized = if matches!(self.source, Source::Dye) {
                let (name, text) = DYES.get(names.len())?;
                if label != name {
                    return None;
                }
                spelling = (*text).to_owned();
                &spelling
            } else {
                label
            };
            let Value::Host(h) = value else { return None };
            let (owner, serial) = jar_object::parse_key(h.key())?;
            if h.kind() != HostKind::JarObject
                || owner != self.class
                || serial.len() < 2
                || !serial.starts_with('0')
                || handles.iter().any(|known| known.origin() == h.origin())
                || !valid_name(serialized)
                || names.contains(serialized)
            {
                return None;
            }
            handles.push(h.clone());
            names.push(serialized.clone());
        }
        Some(Value::Host(HostRef::new_property(Created {
            session,
            name: self.name.clone(),
            kind: "enum",
            values: names,
            constants: handles,
            captured: None,
            dye: matches!(self.source, Source::Dye),
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tom's Storage's `AbstractStorageTerminalBlock$TerminalPos` declares its label
    /// `private String name`, without `final`, and assigns it only in the constructor.
    #[test]
    fn verified_block_enum_label_without_final_must_never_be_reassigned() {
        let accepted = |field: &str, inside: &str, host: &str, hide: &str| -> Option<bool> {
            let source = format!(
                "package demo; public class Terminal {{\n\
                   public enum Pos {{ CENTER(\"center\"), UP(\"up\"); {field} String name;\n\
                     Pos(String name) {{ this.name = name; }}\n\
                     public String getSerializedName() {{ return name; }} {inside} }}\n\
                   public static class Mate {{}}\n\
                   {host}\n\
                 }}"
            );
            let files = crate::runtime::mixin_handlers::testing::javac_release(
                "21",
                "enum-label",
                &[("demo/Terminal.java", &source)],
            )?;
            let classes: Vec<ClassFile> = files
                .iter()
                .filter(|(name, _)| name.starts_with("demo/"))
                .map(|(_, bytes)| ClassFile::parse(bytes).unwrap())
                .collect();
            let find = |name: &str| classes.iter().find(|c| c.name == name);
            let class = find("demo/Terminal$Pos").unwrap();
            assert!(plain_values(class).is_some());
            Some(pure_name(class, &|name| find(name).filter(|_| name != hide)).is_some())
        };
        let Some(plain) = accepted("private", "", "", "") else {
            return;
        };
        assert!(plain, "assigned only in the constructor");
        for (field, inside, host, hide, expected) in [
            ("private final", "", "", "demo/Terminal", true),
            // Another class can write a field that is not private.
            ("", "", "", "", false),
            ("private", "void rename() { name = \"x\"; }", "", "", false),
            (
                "private",
                "",
                "static void f(Pos p) { p.name = \"x\"; }",
                "",
                false,
            ),
            (
                "private",
                "",
                "static class Late { void f(Pos p) { p.name = \"x\"; } }",
                "",
                false,
            ),
            // A nestmate the host does not hold, or that a Mixin changes.
            ("private", "", "", "demo/Terminal", false),
            ("private", "", "", "demo/Terminal$Mate", false),
        ] {
            assert_eq!(
                accepted(field, inside, host, hide),
                Some(expected),
                "{field} | {inside} | {host} | {hide}"
            );
        }
    }

    #[test]
    fn verified_block_dye_domain_and_graph_bounds() {
        let plan = EnumPlan {
            session: 1,
            name: "color".into(),
            class: DYE.into(),
            source: Source::Dye,
            size: 16,
        };
        let mut constants: Vec<_> = DYES
            .iter()
            .enumerate()
            .map(|(i, (label, _))| {
                (
                    Value::Host(HostRef::new(HostKind::JarObject, format!("{DYE}#0{i}"))),
                    (*label).to_owned(),
                )
            })
            .collect();
        let color = plan.finish(1, &constants).unwrap();
        assert!(plan.finish(1, &constants[..15]).is_none());
        constants.swap(2, 3);
        assert!(plan.finish(1, &constants).is_none());
        for (extra, size) in [
            (vec![], 256),
            (vec!["LIT"], 512),
            (vec!["LIT", "OPEN"], 1024),
            (
                vec![
                    "LIT",
                    "OPEN",
                    "POWERED",
                    "WATERLOGGED",
                    "ATTACHED",
                    "BOTTOM",
                ],
                16_384,
            ),
        ] {
            let mut fields = vec![color.clone()];
            fields.extend(
                extra
                    .into_iter()
                    .chain(["ROTATION_16"])
                    .map(|field| Value::Host(HostRef::new(HostKind::BlockStateProperty, field))),
            );
            let mut host = StdHost::new();
            let owner = HostRef::new(HostKind::JarObject, "sample/Dyed#02");
            let declaration = BlockDeclaration {
                owner: owner.clone(),
                vanilla_base: BLOCK_CLASS.into(),
                inherits_getter: false,
                register_hook: false,
                conditional_property: None,
                guarded_unknown: false,
                fields: fields
                    .iter()
                    .cloned()
                    .map(PropertySource::Captured)
                    .collect(),
            };
            assert_eq!(
                declaration.finish(&mut host, &fields),
                size <= MAX_LAZY_STATES
            );
            if size <= MAX_LAZY_STATES {
                let Some(Value::Host(first)) = host.jvm_state(owner.key(), BTreeMap::new()) else {
                    panic!()
                };
                // Dyed graphs up to 512 stay complete; past that they are lazy.
                let graph = host.jvm_block_graph(&first).map(|graph| graph.2.len());
                assert_eq!(graph, (size <= 512).then_some(size));
                assert_eq!(host.jvm_lazy_block(&first).is_some(), size > 512);
            }
        }
    }

    fn get(host: &mut StdHost, state: &Value, property: &Value) -> Option<Value> {
        let call = MethodRef {
            owner: STATE.into(),
            name: "getValue".into(),
            descriptor: super::super::GET.into(),
        };
        host.jvm_block_call(&call, state, std::slice::from_ref(property))
            .unwrap()
    }

    #[test]
    fn verified_block_direction_arrays_keep_membership_and_order() {
        let plan = EnumPlan {
            session: 19,
            name: "orientation".into(),
            class: DIRECTION.into(),
            source: Source::Captured("FACING"),
            size: 6,
        };
        let constant = |name: &str| {
            (
                Value::Ref(Some(format!("enum/{DIRECTION}/{name}"))),
                name.to_owned(),
            )
        };
        let first = constant("NORTH");
        let other = constant("EAST");
        assert!(plan.accepts_length(2));
        let property = plan.finish(19, &[first.clone(), other.clone()]).unwrap();
        let Value::Host(handle) = property else {
            panic!()
        };
        assert_eq!(handle.created_property().unwrap().values, ["north", "east"]);
        // Read back from a state, the subset gives the game's constants.
        let mut host = StdHost::new();
        let owner = HostRef::new(HostKind::JarObject, "sample/Block#03");
        let read = Value::Host(handle.clone());
        assert!(
            BlockDeclaration::for_graph_test(owner.clone(), read.clone())
                .finish(&mut host, std::slice::from_ref(&read))
        );
        for (serialized, constant) in [("north", &first), ("east", &other)] {
            let row = BTreeMap::from([("orientation".to_owned(), serialized.to_owned())]);
            let state = host.jvm_state(owner.key(), row).unwrap();
            assert_eq!(get(&mut host, &state, &read), Some(constant.0.clone()));
        }
        assert!(plan.finish(19, &[first.clone(), first.clone()]).is_none());
        assert!(plan.finish(19, &[other.clone(), first.clone()]).is_none());
        assert!(
            plan.finish(19, &[first.clone(), constant("UNKNOWN")])
                .is_none()
        );
        assert!(
            plan.finish(19, &[first.clone(), (other.0, "SOUTH".into())])
                .is_none()
        );
        assert!(plan.finish(19, &[first]).is_none());
    }

    #[test]
    fn verified_block_enum_requires_the_original_constant_objects() {
        let plan = EnumPlan {
            session: 7,
            name: "mode".into(),
            class: "sample/Mode".into(),
            source: Source::Linked(Arc::new(JarBytes::plain(Vec::new()))),
            size: 2,
        };
        let object = |key: &str| Value::Host(HostRef::new(HostKind::JarObject, key));
        let first = object("sample/Mode#01");
        let second = object("sample/Mode#02");
        let entries = [(first.clone(), "off".into()), (second.clone(), "on".into())];
        assert!(plan.finish(8, &entries).is_none());
        assert!(plan.finish(7, &entries[..1]).is_none());
        for invalid in [
            (first.clone(), "other"),
            (second.clone(), "off"),
            (second.clone(), "Not valid"),
            (object("sample/Mode#3"), "other"),
            (object("sample/Other#04"), "other"),
        ] {
            assert!(
                plan.finish(7, &[entries[0].clone(), (invalid.0, invalid.1.into())])
                    .is_none()
            );
        }
        assert!(plan.accepts_length(entries.len()));
        let property = plan.finish(7, &entries).unwrap();
        let mut host = StdHost::new();
        let owner = HostRef::new(HostKind::JarObject, "sample/Block#05");
        let key = owner.key().to_owned();
        let declaration = BlockDeclaration {
            owner,
            vanilla_base: BLOCK_CLASS.into(),
            inherits_getter: false,
            register_hook: false,
            conditional_property: None,
            guarded_unknown: false,
            fields: vec![PropertySource::Captured(property.clone())],
        };
        assert!(declaration.finish(&mut host, std::slice::from_ref(&property)));
        let first_state = host.jvm_state(&key, BTreeMap::new()).unwrap();
        let call = MethodRef {
            owner: STATE.into(),
            name: "setValue".into(),
            descriptor: SET.into(),
        };
        let set = |host: &mut StdHost, arg: Value| {
            host.jvm_block_call(&call, &first_state, &[property.clone(), arg])
                .unwrap()
        };
        assert_eq!(set(&mut host, first.clone()), Some(first_state.clone()));
        let second_state = set(&mut host, second.clone()).unwrap();
        assert_ne!(second_state, first_state);
        // getValue names the constant's own object, not one that spells alike.
        for (state, constant) in [(&first_state, &first), (&second_state, &second)] {
            let (Some(Value::Host(read)), Value::Host(constant)) =
                (get(&mut host, state, &property), constant)
            else {
                panic!()
            };
            assert_eq!(read.origin(), constant.origin());
        }
        // A second property with the same name and constants is another object.
        let twin = plan.finish(7, &entries).unwrap();
        assert!(get(&mut host, &first_state, &twin).is_none());
        assert!(set(&mut host, object("sample/Mode#02")).is_none());
        assert!(set(&mut host, Value::Ref(Some("on".into()))).is_none());
    }
}
