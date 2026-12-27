//! The Mixins on `MobCategory` that leave `EntityType$Builder.of` and `createNothing` alone.
//!
//! Read with `javap -c -p` from `server-26.3.jar`. Both factories run
//! `EntityType$Builder.<init>(EntityFactory, MobCategory)`, which stores the category and compares
//! it with `CREATURE` and `MISC` by identity. No method of the enum is called on that path, so
//! what the factories need from `MobCategory` is that it initializes and that those two constants
//! stay the objects the caller passes.
//!
//! The initializer constructs the eight constants, stores `$VALUES` and calls
//! `StringRepresentable.fromEnum(MobCategory::values)`. `createNameLookup` captures an array of up
//! to 16 constants in a closure. A longer one is collected into a map at once, which asks every
//! constant for its name and throws on a duplicate. [`MAX_ADDED`] keeps the array short enough.
//!
//! [`Merged::add`] accepts three shapes, each checked on the Mixin's own bytecode:
//!
//! * a hook on `getMaxInstancesPerChunk`, which nothing on that path calls (Carpet);
//! * the same with a constructor hook that only copies the constructor's arguments into `int`
//!   fields the Mixin adds (ServerCore);
//! * an enum Mixin that appends constants through the target's own constructor (Friends & Foes).
//!   sponge-mixin 0.17.5 (`MixinApplicatorEnum`) puts them after the target's constants, numbers
//!   them from the target's count and leaves the original array and its order in front.
//!
//! Each shape is harmless by itself and next to the others, in any order, and also when a config
//! plugin leaves it out. This proves no answer about a capacity or a distance. The constants of the
//! enum Mixin are kept as [`Added`], for a launch where that Mixin is certain to apply
//! (`StdHost::extend_categories`).
use crate::runtime::game_mixin_gate::empty_super_constructor;
use crate::runtime::mixin_handlers::{MemberSummary, MixinSummary, Point, Role, Selector};
use crate::runtime::{Annotation, AnnotationValue, ClassFile, Cp, Method};
use std::collections::BTreeSet;

const ACC_ENUM: u16 = 0x4000;
const SHADOW: &str = "Lorg/spongepowered/asm/mixin/Shadow;";
const INJECT: &str = "Lorg/spongepowered/asm/mixin/injection/Inject;";
const CAPACITY_HOOK: &str =
    "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable;)V";
/// `MobCategory.<init>`: the enum name and ordinal, then the declared arguments.
const CONSTRUCTOR: &str = "(Ljava/lang/String;ILjava/lang/String;Ljava/lang/String;IZZI)V";
const CONSTRUCTOR_HOOK: &str = "(Ljava/lang/String;ILjava/lang/String;Ljava/lang/String;IZZILorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V";

/// 26.3 declares eight constants. `StringRepresentable.PRE_BUILT_MAP_THRESHOLD` is 16.
const MAX_ADDED: usize = 16 - 8;

/// Every field 26.3's `MobCategory` declares.
const TARGET_FIELDS: &[&str] = &[
    "MONSTER",
    "CREATURE",
    "AMBIENT",
    "AXOLOTLS",
    "UNDERGROUND_WATER_CREATURE",
    "WATER_CREATURE",
    "WATER_AMBIENT",
    "MISC",
    "CODEC",
    "max",
    "isFriendly",
    "isPersistent",
    "name",
    "debugAbbreviation",
    "noDespawnDistance",
    "despawnDistance",
    "$VALUES",
];

/// The method names of 26.3's `MobCategory`, and of JDK 25's `Enum` and `Object`. A merged method
/// with one of these could replace or override what the initializer or a caller runs.
/// `StringRepresentable` declares only `getSerializedName` and static methods.
const INHERITED_METHODS: &[&str] = &[
    "values",
    "valueOf",
    "$values",
    "getName",
    "getDebugAbbreviation",
    "getSerializedName",
    "getMaxInstancesPerChunk",
    "isFriendly",
    "isPersistent",
    "getDespawnDistance",
    "getNoDespawnDistance",
    "name",
    "ordinal",
    "toString",
    "equals",
    "hashCode",
    "clone",
    "compareTo",
    "getDeclaringClass",
    "describeConstable",
    "finalize",
    "readObject",
    "readObjectNoData",
    "getClass",
    "notify",
    "notifyAll",
    "wait",
    "wait0",
];

/// One constant the enum Mixin adds. An accepted Mixin may shadow and write `max` and
/// `despawnDistance`; the others are private and final. So `capacity` is only the argument the
/// constructor gets, and answers no getter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Added {
    pub(crate) name: String,
    pub(crate) serialized: String,
    pub(crate) abbreviation: String,
    pub(crate) capacity: i32,
    pub(crate) friendly: bool,
    pub(crate) persistent: bool,
}

/// What the accepted Mixins add to the enum together.
#[derive(Default)]
pub(crate) struct Merged {
    /// The one Mixin that adds constants, by its internal name.
    pub(crate) extension: Option<String>,
    /// Its constants, in the order Mixin numbers them, from the target's count.
    pub(crate) added: Vec<Added>,
    fields: BTreeSet<String>,
    methods: BTreeSet<(String, String)>,
}

impl Merged {
    /// Whether `file` has an accepted shape and shares no added name with those before it.
    /// `summary` must be the summary of `file`.
    pub(crate) fn add(&mut self, summary: &MixinSummary, file: &ClassFile) -> bool {
        let is_enum = file
            .access_flags()
            .is_some_and(|access| access & ACC_ENUM != 0);
        let accepted = if is_enum {
            self.enum_extension(summary, file)
        } else {
            self.hooks(summary, file)
        };
        accepted.is_some()
    }

    /// Carpet's and ServerCore's shapes.
    fn hooks(&mut self, summary: &MixinSummary, file: &ClassFile) -> Option<()> {
        let (_, tags) = crate::runtime::game_hooks::member_annotation_values(file).ok()?;
        if file.super_name != "java/lang/Object" {
            return None;
        }
        for field in &file.fields {
            let name = field.name.as_str();
            let accepted = if summary.added_fields.iter().any(|(added, _)| added == name) {
                // Not final: the constructor hook has to be allowed to store it.
                field.access & 0x0010 == 0
                    && !TARGET_FIELDS.contains(&name)
                    && self.fields.insert(name.to_owned())
            } else {
                // A shadow. The factories read neither field, final or not.
                matches!(name, "max" | "despawnDistance")
            };
            if !accepted || field.descriptor != "I" || field.is_static() {
                return None;
            }
        }
        let (mut constructor, mut capacity, mut recorder) = (false, false, false);
        for member in &summary.members {
            let method = file.method(&member.name, &member.descriptor)?;
            let tags = tags
                .get(&format!("{}|{}", member.name, member.descriptor))
                .map_or(&[] as &[Annotation], Vec::as_slice);
            match &member.role {
                Role::Initializer if !constructor && empty_super_constructor(file, method) => {
                    constructor = true;
                }
                Role::Injector(kind) if kind == "Inject" => {
                    let [tag] = tags else {
                        return None;
                    };
                    // private, not static
                    if tag.descriptor != INJECT || method.access != 0x0002 {
                        return None;
                    }
                    if !capacity && capacity_hook(member, tag) {
                        capacity = true;
                    } else if !recorder
                        && constructor_hook(member, tag)
                        && copies_arguments(file, method, &summary.added_fields)
                    {
                        recorder = true;
                    } else {
                        return None;
                    }
                }
                // public, not static
                Role::Merged
                    if method.access == 0x0001
                        && tags.is_empty()
                        && !INHERITED_METHODS.contains(&member.name.as_str())
                        && self
                            .methods
                            .insert((member.name.clone(), member.descriptor.clone())) => {}
                _ => return None,
            }
        }
        (constructor && capacity).then_some(())
    }

    /// Friends & Foes' shape: exactly what javac writes for an enum whose constants pass literals
    /// to a `@Shadow` constructor.
    fn enum_extension(&mut self, summary: &MixinSummary, file: &ClassFile) -> Option<()> {
        let (field_tags, method_tags) = crate::runtime::game_hooks::member_annotation_values(file).ok()?;
        let this = file.name.as_str();
        let (one, many) = (format!("L{this};"), format!("[L{this};"));
        let shadow = format!("<init>|{CONSTRUCTOR}");
        let (values, constants) = file.fields.split_last()?;
        let shadowed = method_tags.len() == 1
            && method_tags.get(&shadow).is_some_and(|tags| {
                matches!(tags.as_slice(), [tag] if tag.descriptor == SHADOW && tag.values.is_empty())
            });
        // Mixin refuses a constant marked `@Shadow` or `@Unique`. Without ACC_FINAL a constant
        // could have a class of its own.
        if self.extension.is_some()
            || file.access_flags()? | 0x0001 != 0x4031
            || file.super_name != "java/lang/Enum"
            || !file.interfaces().is_empty()
            || !summary.mutable.is_empty()
            || !field_tags.is_empty()
            || !shadowed
            || values.name != "$VALUES"
            || values.descriptor != many
            || values.access != 0x101a
            || constants.is_empty()
            || constants.len() > MAX_ADDED
            || file.methods.len() != 5
        {
            return None;
        }
        for constant in constants {
            let name = constant.name.as_str();
            if constant.descriptor != one
                || constant.access != 0x4019
                || TARGET_FIELDS.contains(&name)
                || !self.fields.insert(name.to_owned())
            {
                return None;
            }
        }
        // Mixin leaves both out, so their code does not matter.
        for (name, descriptor) in [
            ("values", format!("(){many}")),
            ("valueOf", format!("(Ljava/lang/String;){one}")),
        ] {
            if file.method(name, &descriptor)?.access != 0x0009 {
                return None;
            }
        }

        let mut code = Code::of(file, "<init>", CONSTRUCTOR, 0x0002)?;
        code.ops(&[0x2a, 0x2b, 0x1c])?; // aload_0, aload_1, iload_2
        code.method(0xb7, "java/lang/Enum", "<init>", "(Ljava/lang/String;I)V")?;
        code.ops(&[0xb1])?;
        code.end()?;

        let array = format!("(){many}");
        let mut code = Code::of(file, "$values", &array, 0x100a)?;
        code.same_int(constants.len())?;
        code.class(0xbd, this)?; // anewarray
        for (index, constant) in constants.iter().enumerate() {
            code.ops(&[0x59])?; // dup
            code.same_int(index)?;
            code.field(0xb2, this, &constant.name, &one)?;
            code.ops(&[0x53])?; // aastore
        }
        code.ops(&[0xb0])?;
        code.end()?;

        // `MixinApplicatorEnum$EnumClinit` adds the target's count to the first int constant of
        // each block, which is the ordinal here, and joins the arrays before `$VALUES` is stored.
        let mut code = Code::of(file, "<clinit>", "()V", 0x0008)?;
        let mut added = Vec::with_capacity(constants.len());
        for (index, constant) in constants.iter().enumerate() {
            code.class(0xbb, this)?;
            code.ops(&[0x59])?;
            (code.string()? == constant.name.as_str()).then_some(())?;
            code.same_int(index)?;
            let serialized = code.string()?.to_owned();
            let abbreviation = code.string()?.to_owned();
            let capacity = code.int()?;
            let friendly = code.bool()?;
            let persistent = code.bool()?;
            code.int()?; // despawn distance
            code.method(0xb7, this, "<init>", CONSTRUCTOR)?;
            code.field(0xb3, this, &constant.name, &one)?;
            added.push(Added {
                name: constant.name.to_string(),
                serialized,
                abbreviation,
                capacity,
                friendly,
                persistent,
            });
        }
        code.method(0xb8, this, "$values", &array)?;
        code.field(0xb3, this, "$VALUES", &many)?;
        code.ops(&[0xb1])?;
        code.end()?;

        self.extension = Some(this.to_owned());
        self.added = added;
        Some(())
    }
}

/// Whether the one selector of `member` is `name`, with no descriptor or this one.
fn selects(member: &MemberSummary, name: &str, descriptor: &str) -> bool {
    matches!(member.selectors.as_slice(), [Selector::Exact { name: n, descriptor: d }]
        if n == name && d.as_deref().is_none_or(|d| d == descriptor))
}

fn capacity_hook(member: &MemberSummary, tag: &Annotation) -> bool {
    selects(member, "getMaxInstancesPerChunk", "()I")
        && member.points == [Point::Head]
        && member.descriptor == CAPACITY_HOOK
        && tag
            .values
            .keys()
            .all(|key| matches!(key, "method" | "at" | "cancellable"))
}

/// `@Inject(method = "<init>", at = @At("RETURN"))` that takes every argument. Any further key
/// (an ordinal, a slice, `locals`) could keep Mixin from finding the point.
fn constructor_hook(member: &MemberSummary, tag: &Annotation) -> bool {
    let at = match tag.values.get("at") {
        Some(AnnotationValue::Array(points)) if points.len() == 1 => points.first(),
        at => at,
    };
    selects(member, "<init>", CONSTRUCTOR)
        && member.points == [Point::Return]
        && member.descriptor == CONSTRUCTOR_HOOK
        && tag.values.keys().all(|key| matches!(key, "method" | "at"))
        && matches!(at, Some(AnnotationValue::Annotation(at))
            if at.values.keys().all(|key| key == "value"))
}

/// Whether `method` only copies its arguments and constants into `int` fields the Mixin adds.
/// Every branch goes forward, so it ends. `this` is the one object it uses, so nothing throws.
fn copies_arguments(file: &ClassFile, method: &Method, added: &[(String, String)]) -> bool {
    let Some(mut code) = Code::of(file, &method.name, &method.descriptor, method.access) else {
        return false;
    };
    while let Some(op) = code.u1() {
        let known = match op {
            // iconst_m1 to iconst_5, iload_1 to iload_3, aload_0, return
            0x02..=0x08 | 0x1b..=0x1d | 0x2a | 0xb1 => true,
            // bipush, iload
            0x10 | 0x15 => code.u1().is_some(),
            0x11 => code.u2().is_some(),
            // ifeq, ifne, goto
            0x99 | 0x9a | 0xa7 => code.u2().is_some_and(|offset| offset as i16 > 0),
            // putfield
            0xb5 => code
                .u2()
                .and_then(|index| file.field_ref(index).ok())
                .is_some_and(|field| {
                    field.owner == file.name
                        && field.descriptor == "I"
                        && added
                            .iter()
                            .any(|(n, d)| *n == field.name && *d == field.descriptor)
                }),
            _ => false,
        };
        if !known {
            return false;
        }
    }
    true
}

/// Reads one method's code against the only sequence a rule accepts.
struct Code<'a> {
    file: &'a ClassFile,
    rest: &'a [u8],
}

impl<'a> Code<'a> {
    /// The code of the method with exactly these access flags and no exception handler.
    fn of(file: &'a ClassFile, name: &str, descriptor: &str, access: u16) -> Option<Self> {
        let method = file.method(name, descriptor)?;
        let handlers = file.exception_handlers(name, descriptor).ok()?;
        (file.meta.reparsable && method.access == access && handlers.is_empty()).then_some(())?;
        Some(Self {
            file,
            rest: method.code.as_deref()?,
        })
    }

    fn u1(&mut self) -> Option<u8> {
        let (&byte, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(byte)
    }

    fn u2(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes([self.u1()?, self.u1()?]))
    }

    fn ops(&mut self, ops: &[u8]) -> Option<()> {
        self.rest = self.rest.strip_prefix(ops)?;
        Some(())
    }

    fn end(&self) -> Option<()> {
        self.rest.is_empty().then_some(())
    }

    fn class(&mut self, op: u8, name: &str) -> Option<()> {
        self.ops(&[op])?;
        let index = self.u2()?;
        (crate::runtime::class_name(&self.file.pool, index).ok()? == name).then_some(())
    }

    fn field(&mut self, op: u8, owner: &str, name: &str, descriptor: &str) -> Option<()> {
        self.ops(&[op])?;
        let field = self.u2().and_then(|i| self.file.field_ref(i).ok())?;
        (field.owner == owner && field.name == name && field.descriptor == descriptor).then_some(())
    }

    fn method(&mut self, op: u8, owner: &str, name: &str, descriptor: &str) -> Option<()> {
        self.ops(&[op])?;
        let method = self.u2().and_then(|i| self.file.method_ref(i).ok())?;
        (method.owner == owner && method.name == name && method.descriptor == descriptor)
            .then_some(())
    }

    /// What `ldc` or `ldc_w` loads.
    fn constant(&mut self, op: u8) -> Option<&'a Cp> {
        let index = match op {
            0x12 => u16::from(self.u1()?),
            0x13 => self.u2()?,
            _ => return None,
        };
        self.file.pool.get(usize::from(index))
    }

    fn string(&mut self) -> Option<&'a str> {
        let op = self.u1()?;
        match self.constant(op)? {
            Cp::String(text) => match self.file.pool.get(usize::from(*text))? {
                Cp::Utf8(text) => Some(text.as_str()),
                _ => None,
            },
            _ => None,
        }
    }

    fn int(&mut self) -> Option<i32> {
        match self.u1()? {
            op @ 0x02..=0x08 => Some(i32::from(op) - 3),
            0x10 => Some(i32::from(self.u1()? as i8)),
            0x11 => Some(i32::from(self.u2()? as i16)),
            op => match self.constant(op)? {
                Cp::Integer(value) => Some(*value),
                _ => None,
            },
        }
    }

    fn same_int(&mut self, expected: usize) -> Option<()> {
        (usize::try_from(self.int()?).ok()? == expected).then_some(())
    }

    fn bool(&mut self) -> Option<bool> {
        match self.int()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::{summarize, testing::javac};
    use std::collections::BTreeMap;

    const STUBS: &[(&str, &str)] = &[
        (
            "org/spongepowered/asm/mixin/Unique.java",
            "package org.spongepowered.asm.mixin; public @interface Unique {}",
        ),
        (
            "org/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable.java",
            "package org.spongepowered.asm.mixin.injection.callback; public class CallbackInfoReturnable<R> extends CallbackInfo { public void setReturnValue(R value) {} }",
        ),
        (
            "net/minecraft/world/entity/MobCategory.java",
            "package net.minecraft.world.entity; public enum MobCategory { MONSTER }",
        ),
    ];

    /// Every type of `body` that starts with `@Mixin` targets `MobCategory`.
    fn compile(name: &str, body: &str) -> Option<BTreeMap<String, ClassFile>> {
        let body = format!(
            "package demo;\n\
             import org.spongepowered.asm.mixin.*;\n\
             import org.spongepowered.asm.mixin.injection.*;\n\
             import org.spongepowered.asm.mixin.injection.callback.*;\n\
             {}",
            body.replace(
                "@Mixin",
                "@Mixin(net.minecraft.world.entity.MobCategory.class)"
            )
        );
        let sources: Vec<_> = STUBS
            .iter()
            .copied()
            .chain([("demo/Sources.java", body.as_str())])
            .collect();
        Some(
            javac(name, &sources)?
                .into_values()
                .map(|bytes| {
                    let file = ClassFile::parse(&bytes).unwrap();
                    (file.name.clone(), file)
                })
                .collect(),
        )
    }

    /// The added enum Mixin if every one of `mixins` is accepted, in this order.
    fn merge(classes: &BTreeMap<String, ClassFile>, mixins: &[&str]) -> Option<Option<String>> {
        let mut merged = Merged::default();
        for mixin in mixins {
            let name = format!("demo/{mixin}");
            let summary = summarize(&name, &|class: &str| classes.get(class));
            assert_eq!(summary.targets, ["net/minecraft/world/entity/MobCategory"]);
            if !merged.add(&summary, &classes[&name]) {
                return None;
            }
        }
        Some(merged.extension)
    }

    const CAPACITY: &str = r#"
        @Inject(method="getMaxInstancesPerChunk", at=@At("HEAD"), cancellable=true)
        private void capacity(CallbackInfoReturnable<Integer> ci) { ci.setReturnValue(1); }
    "#;
    const RECORDER: &str = r#"
        @Inject(method="<init>", at=@At("RETURN"))
        private void created(String constant, int ordinal, String name, String shortName, int cap,
                boolean friendly, boolean persistent, int distance, CallbackInfo ci) {
            BODY
        }
    "#;
    /// What the three Mixins of the pack do, with their names changed.
    fn pack() -> String {
        let record = RECORDER.replace(
            "BODY",
            "this.original = cap; this.current = cap; this.interval = persistent ? 400 : 1;",
        );
        format!(
            r#"
            @Mixin class Carpet {{
                @Shadow @Final private int max;
                {CAPACITY}
                public int initialCap() {{ return max; }}
            }}
            @Mixin class Core {{
                @Shadow @Final @Mutable private int max;
                @Shadow @Final @Mutable private int despawnDistance;
                @Unique private int original;
                @Unique private int current;
                @Unique private int interval;
                {record}
                {CAPACITY}
                public int original() {{ return original; }}
                public void scale(double by) {{ current = (int) (original * by); }}
            }}
            @Mixin enum Friends {{
                GLARES("glares", "GL", 15, true, false, 128),
                RASCALS("rascals", "RA", 40000, false, true, 32);
                @Shadow Friends(String name, String shortName, int cap, boolean friendly,
                        boolean persistent, int distance) {{}}
            }}
            "#
        )
    }

    #[test]
    fn the_packs_shapes_are_accepted_in_every_order() {
        let Some(classes) = compile("category-pack", &pack()) else {
            return;
        };
        let friends = Some("demo/Friends".to_owned());
        assert_eq!(merge(&classes, &["Carpet"]), Some(None));
        assert_eq!(merge(&classes, &["Core"]), Some(None));
        assert_eq!(merge(&classes, &["Friends"]), Some(friends.clone()));
        for order in [
            ["Carpet", "Friends", "Core"],
            ["Carpet", "Core", "Friends"],
            ["Friends", "Carpet", "Core"],
            ["Friends", "Core", "Carpet"],
            ["Core", "Carpet", "Friends"],
            ["Core", "Friends", "Carpet"],
        ] {
            assert_eq!(merge(&classes, &order), Some(friends.clone()), "{order:?}");
        }
        // Two enum Mixins, and two that add the same members.
        assert_eq!(merge(&classes, &["Friends", "Friends"]), None);
        assert_eq!(merge(&classes, &["Core", "Core"]), None);
    }

    #[test]
    fn the_enum_mixins_constants_keep_their_literals_and_order() {
        let Some(classes) = compile("category-added", &pack()) else {
            return;
        };
        let mut merged = Merged::default();
        for name in ["demo/Carpet", "demo/Friends", "demo/Core"] {
            let summary = summarize(name, &|class: &str| classes.get(class));
            assert!(merged.add(&summary, &classes[name]), "{name}");
        }
        let added =
            |name: &str, serialized: &str, abbreviation: &str, capacity, friendly, persistent| {
                Added {
                    name: name.into(),
                    serialized: serialized.into(),
                    abbreviation: abbreviation.into(),
                    capacity,
                    friendly,
                    persistent,
                }
            };
        assert_eq!(
            merged.added,
            [
                added("GLARES", "glares", "GL", 15, true, false),
                added("RASCALS", "rascals", "RA", 40000, false, true),
            ]
        );
    }

    #[test]
    fn other_class_mixins_are_refused() {
        let recorder = |body: &str| format!("{CAPACITY}{}", RECORDER.replace("BODY", body));
        let cases = [
            // The hook the proof is about is missing.
            ("NoHook", "public int extra() { return 0; }".to_owned()),
            (
                "OtherGetter",
                CAPACITY.replace("getMaxInstancesPerChunk", "getDespawnDistance"),
            ),
            (
                "StaticHook",
                CAPACITY.replace("private void", "private static void"),
            ),
            // A constructor hook may only record.
            (
                "Calls",
                format!("@Unique private int a; {}", recorder("a = name.length();")),
            ),
            ("Throws", recorder("throw null;")),
            ("Loops", recorder("while (cap != 0) {}")),
            (
                "Divides",
                format!("@Unique private int a; {}", recorder("a = 1 / cap;")),
            ),
            (
                "StoresShadow",
                format!("@Shadow @Mutable private int max; {}", recorder("max = 0;")),
            ),
            (
                "StoresStatic",
                format!("static int a; {}", recorder("a = cap;")),
            ),
            (
                "PartialArguments",
                format!(
                    r#"{CAPACITY} @Inject(method="<init>", at=@At("RETURN")) private void created(CallbackInfo ci) {{}}"#
                ),
            ),
            (
                "AtHead",
                recorder("").replace(r#"@At("RETURN")"#, r#"@At("HEAD")"#),
            ),
            (
                "WithOrdinal",
                recorder("").replace(r#"@At("RETURN")"#, r#"@At(value="RETURN", ordinal=1)"#),
            ),
            (
                "SecondRecorder",
                format!(
                    "{}{}",
                    recorder(""),
                    RECORDER.replace("BODY", "").replace("created", "again")
                ),
            ),
            // The initializer or the codec could reach these.
            (
                "StaticInitializer",
                format!(
                    r#"{CAPACITY} @Inject(method="<clinit>", at=@At("TAIL")) private static void done(CallbackInfo ci) {{}}"#
                ),
            ),
            (
                "OwnConstructor",
                format!("{CAPACITY} OwnConstructor() {{ throw null; }}"),
            ),
            (
                "FieldInitializer",
                format!("{CAPACITY} @Unique private int a = 1;"),
            ),
            (
                "Named",
                format!(r#"{CAPACITY} public String getSerializedName() {{ return "x"; }}"#),
            ),
            (
                "Finalizer",
                format!("{CAPACITY} public void finalize() {{}}"),
            ),
            (
                "OtherShadow",
                format!("{CAPACITY} @Shadow private int isFriendly;"),
            ),
            (
                "ObjectField",
                format!("{CAPACITY} @Unique private Object a;"),
            ),
            ("SameField", format!("{CAPACITY} @Unique private int max;")),
        ];
        let body: String = cases
            .iter()
            .map(|(name, body)| format!("@Mixin class {name} {{ {body} }}\n"))
            .collect();
        let Some(classes) = compile("category-class-refusals", &body) else {
            return;
        };
        for (name, _) in &cases {
            assert_eq!(merge(&classes, &[*name]), None, "{name}");
        }
    }

    #[test]
    fn other_enum_mixins_are_refused() {
        const ONE: &str = r#"A("a", "A", 1, true, false, 128)"#;
        let constants = |count: usize| {
            (0..count)
                .map(|i| format!(r#"C{i}("c{i}", "C{i}", 1, true, false, 128)"#))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let shadow = |name: &str, body: &str| {
            format!(
                "@Shadow {name}(String name, String shortName, int cap, boolean friendly, \
                 boolean persistent, int distance) {{ {body} }}"
            )
        };
        let plain = |name: &str, constants: &str| {
            format!(
                "@Mixin enum {name} {{ {constants}; {} }}\n",
                shadow(name, "")
            )
        };
        let cases = [
            ("NoConstants", plain("NoConstants", "")),
            // Seventeen constants fill the codec's map in the initializer.
            ("Nine", plain("Nine", &constants(9))),
            ("SameName", plain("SameName", &ONE.replace("A(", "MISC("))),
            ("Bodied", plain("Bodied", &format!("{ONE} {{}}"))),
            (
                "Computed",
                plain("Computed", &ONE.replace("1,", "Integer.parseInt(\"1\"),")),
            ),
            (
                "Implements",
                plain("Implements", ONE)
                    .replace("Implements {", "Implements implements Runnable {")
                    .replace("; @Shadow", "; public void run() {} @Shadow"),
            ),
            (
                "BusyConstructor",
                format!(
                    "@Mixin enum BusyConstructor {{ {ONE}; {} }}\n",
                    shadow("BusyConstructor", "System.gc();")
                ),
            ),
            (
                "Unshadowed",
                plain("Unshadowed", ONE).replace("@Shadow", ""),
            ),
            (
                "OtherConstructor",
                "@Mixin enum OtherConstructor { A; @Shadow OtherConstructor() {} }\n".to_owned(),
            ),
            (
                "ExtraMember",
                plain("ExtraMember", ONE).replace("; @Shadow", "; static int a; @Shadow"),
            ),
            (
                "Initializer",
                plain("Initializer", ONE).replace("; @Shadow", "; static { System.gc(); } @Shadow"),
            ),
        ];
        let body: String = cases.iter().map(|(_, source)| source.as_str()).collect();
        let accepted = plain("Eight", &constants(8));
        let Some(classes) = compile("category-enum-refusals", &(body + &accepted)) else {
            return;
        };
        assert_eq!(merge(&classes, &["Eight"]), Some(Some("demo/Eight".into())));
        for (name, _) in &cases {
            assert_eq!(merge(&classes, &[*name]), None, "{name}");
        }
    }

    #[test]
    fn mixins_that_share_an_added_name_are_refused_together() {
        let body = format!(
            r#"
            @Mixin class First {{ {CAPACITY} @Unique private int a; public int m() {{ return a; }} }}
            @Mixin class SameField {{ {CAPACITY} @Unique private int a; }}
            @Mixin class SameMethod {{ {CAPACITY} public int m() {{ return 0; }} }}
            @Mixin class Overload {{ {CAPACITY} public int m(int a) {{ return a; }} }}
            @Mixin enum One {{ A("a", "A", 1, true, false, 128);
                @Shadow One(String n, String s, int c, boolean f, boolean p, int d) {{}} }}
            @Mixin class Taken {{ {CAPACITY} @Unique private int A; }}
            "#
        );
        let Some(classes) = compile("category-names", &body) else {
            return;
        };
        for (other, accepted) in [
            ("SameField", false),
            ("SameMethod", false),
            ("Overload", true),
        ] {
            for pair in [["First", other], [other, "First"]] {
                assert_eq!(merge(&classes, &pair), accepted.then_some(None), "{pair:?}");
            }
        }
        for pair in [["One", "Taken"], ["Taken", "One"]] {
            assert_eq!(merge(&classes, &pair), None, "{pair:?}");
        }
    }
}
