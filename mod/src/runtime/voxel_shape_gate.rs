//! Wave 1220 P9: whether the host's `VoxelShape` answers ([`crate::runtime::voxel_shape`]) are what this
//! pack's real game would give.
//!
//! The models are exact ports of 26.3's shape bytecode (pinned by
//! `tests/voxel_shape_oracle.rs` against the real classes). They stand for that bytecode only:
//! a selected Mixin that rewrites a shape class changes what real Fabric answers. lithium 0.26.5,
//! for one, `@Overwrite`s `Shapes.create` (so `Block.box` returns lithium's own shape classes),
//! injects into `Shapes.createIndexMerger` and overwrites `CubeVoxelShape.getCoords` and
//! `CubePointRange.getDouble`. Every shape answer the HotSpot host gives therefore asks
//! [`Runtime::shape_answer_blocked`] first and counts the call when it says so.
//!
//! What is checked, over [`Runtime::selected_mixins_targeting`] (everything real Mixin weaves):
//!
//! * any selected Mixin on a geometry class of `net/minecraft/world/phys/shapes` or on `AABB`
//!   (which `bounds` / `toAabbs` construct) blocks every shape answer, unless it only adds
//!   accessor/invoker members ([`only_adds_accessors`]); `AABB`'s own members ask only about
//!   Mixins on `AABB`;
//! * for `Block`'s static helpers (`box`, `cube`, `column`, reached through `Block` or any vanilla
//!   subclass as the symbolic owner), a selected Mixin on any class from the owner up to `Block`
//!   that declares that name and descriptor (an `@Overwrite`, or a static that would take over
//!   resolution) or names it in any annotation string (an injector selecting it).
//!
//! The collision contexts in the same package are not geometry and are not checked.

use crate::runtime::{AnnotationValue, ClassFile, Host, MethodRef, Runtime};

/// The geometry classes of 26.3's `net/minecraft/world/phys/shapes` package (every class of the
/// package in the 26.3 server jar but the collision contexts, their nested classes and
/// `package-info`), plus `AABB`.
pub(crate) const SHAPE_GEOMETRY_CLASSES: &[&str] = &[
    "net/minecraft/world/phys/shapes/ArrayVoxelShape",
    "net/minecraft/world/phys/shapes/ArrayVoxelShape$1",
    "net/minecraft/world/phys/shapes/BitSetDiscreteVoxelShape",
    "net/minecraft/world/phys/shapes/BooleanOp",
    "net/minecraft/world/phys/shapes/CubePointRange",
    "net/minecraft/world/phys/shapes/CubeVoxelShape",
    "net/minecraft/world/phys/shapes/DiscreteCubeMerger",
    "net/minecraft/world/phys/shapes/DiscreteVoxelShape",
    "net/minecraft/world/phys/shapes/DiscreteVoxelShape$IntFaceConsumer",
    "net/minecraft/world/phys/shapes/DiscreteVoxelShape$IntLineConsumer",
    "net/minecraft/world/phys/shapes/IdenticalMerger",
    "net/minecraft/world/phys/shapes/IndexMerger",
    "net/minecraft/world/phys/shapes/IndexMerger$IndexConsumer",
    "net/minecraft/world/phys/shapes/IndirectMerger",
    "net/minecraft/world/phys/shapes/NonOverlappingMerger",
    "net/minecraft/world/phys/shapes/OffsetDoubleList",
    "net/minecraft/world/phys/shapes/Shapes",
    "net/minecraft/world/phys/shapes/Shapes$DoubleLineConsumer",
    "net/minecraft/world/phys/shapes/SliceShape",
    "net/minecraft/world/phys/shapes/SubShape",
    "net/minecraft/world/phys/shapes/VoxelShape",
    "net/minecraft/world/phys/AABB",
];

const BLOCK: &str = "net/minecraft/world/level/block/Block";
const AABB: &str = "net/minecraft/world/phys/AABB";
const SHAPE_RETURN: &str = ")Lnet/minecraft/world/phys/shapes/VoxelShape;";
/// `Block`'s static shape helpers the host models (26.3 declares them on `Block` only: a scan of
/// every `net/minecraft` class of the server jar found no other declaration of these names
/// returning `VoxelShape`, so `X.box(...)` resolves to `Block.box` for every subclass `X`).
const BLOCK_HELPERS: &[&str] = &["box", "cube", "column"];

/// Whether `m` is a call the shape models answer: a member of a shape geometry class, or one of
/// `Block`'s static shape helpers through `Block` or a vanilla subclass of it.
pub(crate) fn is_shape_call(m: &MethodRef) -> bool {
    SHAPE_GEOMETRY_CLASSES.contains(&m.owner.as_str()) || block_helper_owner(m)
}

/// `m` is `box`/`cube`/`column` returning `VoxelShape` on `Block` or a vanilla subclass (by
/// 26.3's block hierarchy table, `vanilla_block_use_methods`; a class it lacks is not one).
pub(crate) fn block_helper_owner(m: &MethodRef) -> bool {
    BLOCK_HELPERS.contains(&m.name.as_str())
        && m.descriptor.starts_with("(D")
        && m.descriptor.ends_with(SHAPE_RETURN)
        && crate::runtime::vanilla_block_use_methods::extends(&m.owner, BLOCK)
}

/// `owner` and its superclasses up to `Block` (static method resolution walks exactly those
/// before it finds `Block`'s helper); `owner` extends `Block` by [`block_helper_owner`].
fn chain_to_block(owner: &str) -> Vec<&str> {
    let mut chain = vec![owner];
    let mut current = owner;
    while current != BLOCK {
        let Some(superclass) = crate::runtime::vanilla_block_use_methods::superclass(current) else {
            break;
        };
        chain.push(superclass);
        current = superclass;
    }
    chain
}

/// A Mixin class that is an interface of `@Accessor` / `@Invoker` members only (abstract or
/// static; no superinterface, no field, no class initializer), or an empty interface. Woven, it
/// adds members to its target and changes none the target already has. A setter accessor (one
/// returning `void`), `@Mutable` or not, does not qualify: it writes state the real game's later
/// answers read (a `@Mutable` one even `Shapes.BLOCK`), while HotSpot leaves it unapplied (as
/// `Configs.onlyAddsAccessors` after the P4 review, P3-2).
pub(crate) fn only_adds_accessors(class: &ClassFile) -> bool {
    const ACC_INTERFACE: u16 = 0x0200;
    const ACC_STATIC: u16 = 0x0008;
    const ACC_ABSTRACT: u16 = 0x0400;
    if class
        .access_flags()
        .is_none_or(|flags| flags & ACC_INTERFACE == 0)
        || !class.interfaces().is_empty()
        || !class.fields.is_empty()
    {
        return false;
    }
    class.methods.iter().all(|method| {
        if method.access & (ACC_STATIC | ACC_ABSTRACT) == 0 || method.name.as_str() == "<clinit>" {
            return false;
        }
        let mut generated = false;
        for annotation in &method.annotations {
            match annotation.descriptor.as_str() {
                "Lorg/spongepowered/asm/mixin/gen/Accessor;" => {
                    if method.descriptor.as_str().ends_with(")V") {
                        return false;
                    }
                    generated = true;
                }
                "Lorg/spongepowered/asm/mixin/gen/Invoker;" => generated = true,
                other
                    if other.starts_with("Lorg/spongepowered/")
                        || other.starts_with("Lcom/llamalad7/") =>
                {
                    return false;
                }
                _ => {}
            }
        }
        generated
    })
}

/// Whether any annotation value (recursively) is a string containing `name`.
fn names_in(value: &AnnotationValue, name: &str) -> bool {
    match value {
        AnnotationValue::String(text) => text.as_str().contains(name),
        AnnotationValue::Array(items) => items.iter().any(|item| names_in(item, name)),
        AnnotationValue::Annotation(nested) => {
            nested.values.iter().any(|(_, value)| names_in(value, name))
        }
        _ => false,
    }
}

/// Whether woven Mixin `class` may change static `name(descriptor)` of its target: it declares
/// that method, or one of its methods carries an annotation whose strings name it.
fn may_touch_static(class: &ClassFile, name: &str, descriptor: &str) -> bool {
    class.methods.iter().any(|method| {
        (method.name.as_str() == name && method.descriptor.as_str() == descriptor)
            || method.annotations.iter().any(|annotation| {
                annotation
                    .values
                    .iter()
                    .any(|(_, value)| names_in(value, name))
            })
    })
}

impl<H: Host> Runtime<'_, H> {
    fn selected_mixin_class(&self, mixin: &str) -> Option<&ClassFile> {
        let internal = mixin.replace('.', "/");
        self.class(&internal)
    }

    /// Whether a selected Mixin may make the host's answer for shape call `m` differ from the
    /// real game's (module docs). An unreadable Mixin class counts as one that may.
    pub(crate) fn shape_answer_blocked(&self, m: &MethodRef) -> bool {
        // `AABB`'s own members read and build only `AABB`s: a Mixin on a shape class does not
        // reach them, so only Mixins on `AABB` itself are asked.
        let classes: &[&str] = if m.owner == AABB {
            &[AABB]
        } else {
            SHAPE_GEOMETRY_CLASSES
        };
        for class in classes {
            for mixin in self.selected_mixins_targeting(class) {
                if !self
                    .selected_mixin_class(&mixin)
                    .is_some_and(only_adds_accessors)
                {
                    return true;
                }
            }
        }
        if !block_helper_owner(m) {
            return false;
        }
        chain_to_block(&m.owner).into_iter().any(|class| {
            self.selected_mixins_targeting(class).iter().any(|mixin| {
                self.selected_mixin_class(mixin)
                    .is_none_or(|file| may_touch_static(file, &m.name, &m.descriptor))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    //! The gate through `HostSession::dispatch` (what the HotSpot bridge calls): a pack jar whose
    //! config selects one Mixin, compiled with javac against annotation stubs. The stubs keep
    //! sponge-mixin 0.8.7's retention (`@Mixin` CLASS, member annotations RUNTIME): the parser
    //! reads member annotations from `RuntimeVisibleAnnotations` only. Skipped without a JDK,
    //! like the crate's other javac fixtures.
    use crate::runtime::hotspot_api::{Access, HostSession, Routes};
    use crate::runtime::{MethodRef, NativeJar, StdHost, Value, voxel_shape_view};
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::sync::Arc;

    const STUBS: &[(&str, &str)] = &[
        (
            "net/minecraft/world/phys/shapes/VoxelShape.java",
            "package net.minecraft.world.phys.shapes; public abstract class VoxelShape { }",
        ),
        (
            "org/spongepowered/asm/mixin/Mixin.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
        ),
        (
            "org/spongepowered/asm/mixin/Overwrite.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Overwrite { }",
        ),
        (
            "org/spongepowered/asm/mixin/Mutable.java",
            "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Mutable { }",
        ),
        (
            "org/spongepowered/asm/mixin/gen/Accessor.java",
            "package org.spongepowered.asm.mixin.gen; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Accessor { String value() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/At.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target({}) public @interface At { String value() default \"\"; }",
        ),
        (
            "org/spongepowered/asm/mixin/injection/Inject.java",
            "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Inject { String[] method(); At[] at(); }",
        ),
    ];

    fn javac() -> Option<PathBuf> {
        let javac = std::env::var_os("JAVA_HOME")
            .map(|home| PathBuf::from(home).join("bin/javac"))
            .filter(|path| path.exists())
            .unwrap_or_else(|| PathBuf::from("javac"));
        std::process::Command::new(&javac)
            .arg("-version")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|_| javac)
    }

    /// A jar holding mixin `demo.mx.<name>` (from `source`), selected by its config.
    fn mixin_jar(tag: &str, name: &str, source: &str) -> Option<NativeJar> {
        let javac = javac()?;
        let root =
            std::env::temp_dir().join(format!("hnj-shape-gate-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut paths = Vec::new();
        for (relative, body) in STUBS
            .iter()
            .copied()
            .chain([(format!("demo/mx/{name}.java").as_str(), source)])
        {
            let path = root.join("src").join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, body).unwrap();
            paths.push(path);
        }
        let classes = root.join("classes");
        let status = std::process::Command::new(javac)
            .args(["--release", "17", "-nowarn", "-d"])
            .arg(&classes)
            .args(&paths)
            .status()
            .unwrap();
        assert!(status.success(), "javac failed for {tag}");
        let bytes = std::fs::read(classes.join(format!("demo/mx/{name}.class"))).unwrap();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let config = format!(r#"{{"package":"demo.mx","mixins":["{name}"]}}"#);
        for (entry, body) in [
            (format!("demo/mx/{name}.class"), bytes),
            ("demo.mixins.json".to_owned(), config.into_bytes()),
            (
                "fabric.mod.json".to_owned(),
                br#"{"schemaVersion":1,"id":"demo","version":"1.0","mixins":["demo.mixins.json"]}"#
                    .to_vec(),
            ),
        ] {
            zip.start_file(entry, opts).unwrap();
            zip.write_all(&body).unwrap();
        }
        let jar = NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        Some(jar)
    }

    fn box_call(owner: &str) -> MethodRef {
        MethodRef {
            owner: owner.into(),
            name: "box".into(),
            descriptor: "(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;".into(),
        }
    }

    const SHAPES: &str = "net/minecraft/world/phys/shapes/Shapes";
    const BLOCK: &str = "net/minecraft/world/level/block/Block";
    const BASE_ENTITY: &str = "net/minecraft/world/level/block/BaseEntityBlock";

    /// For each of `Shapes.box`, `Block.box` and `BaseEntityBlock.box` (a pixel box), whether the
    /// session answered it with a host shape (`true`) or counted it (`false`).
    fn answered(jar: NativeJar) -> [bool; 3] {
        let mut session = HostSession::new(jar, StdHost::new(), Arc::new(Routes::default()));
        let mut ctx = session.enter();
        [SHAPES, BLOCK, BASE_ENTITY].map(|owner| {
            let scale = if owner == SHAPES { 1.0 / 16.0 } else { 1.0 };
            let args = [1.0, 0.0, 1.0, 15.0, 14.0, 15.0].map(|v| Value::Float(v * scale));
            let before = ctx.host_for_test().unknown_host_call_count();
            let answer = ctx.call_member(Access::Static, box_call(owner), None, &args);
            let counted = ctx.host_for_test().unknown_host_call_count() > before;
            match answer {
                Ok(value) if !counted => {
                    let (class, boxes, _) =
                        voxel_shape_view(ctx.host_for_test(), &value).expect("a host shape");
                    assert_eq!(class, "ArrayVoxelShape", "{owner}");
                    assert_eq!(boxes, vec![[0.0625, 0.0, 0.0625, 0.9375, 0.875, 0.9375]]);
                    true
                }
                _ => {
                    assert!(counted, "{owner}: not answered and not counted");
                    false
                }
            }
        })
    }

    fn empty_jar() -> NativeJar {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"schemaVersion":1,"id":"demo","version":"1.0"}"#)
            .unwrap();
        NativeJar::from_bytes(&zip.finish().unwrap().into_inner()).unwrap()
    }

    #[test]
    fn w1220_shape_answers_follow_the_selected_mixins() {
        // No Mixin: all three answered, `BaseEntityBlock.box` resolving to `Block.box`.
        assert_eq!(answered(empty_jar()), [true, true, true]);
        let cases: &[(&str, &str, &str, [bool; 3])] = &[
            // lithium's shape: a handler on `Shapes.create` counts every shape answer.
            (
                "shapes-inject",
                "ShapesHook",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public abstract class ShapesHook {
  @Inject(method = \"create(DDDDDD)Lnet/minecraft/world/phys/shapes/VoxelShape;\", at = @At(\"HEAD\")) private static void head(Object ci) {} }",
                [false, false, false],
            ),
            // An accessor-only interface on VoxelShape changes no member: still answered.
            (
                "voxel-accessor",
                "VoxelAccess",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.VoxelShape\") public interface VoxelAccess {
  @Accessor(\"shape\") Object getShape(); }",
                [true, true, true],
            ),
            // A setter accessor on Shapes (no `@Mutable` needed to fail: that alone would) writes
            // what later answers read: every answer counted.
            (
                "shapes-setter",
                "ShapesSetter",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.gen.*;
@Mixin(targets = \"net.minecraft.world.phys.shapes.Shapes\") public interface ShapesSetter {
  @Accessor(\"BLOCK\") static void setBlock(net.minecraft.world.phys.shapes.VoxelShape shape) { throw new AssertionError(); } }",
                [false, false, false],
            ),
            // A handler on another Block method cannot change the static `box`.
            (
                "block-other",
                "BlockUse",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.Block\") public abstract class BlockUse {
  @Inject(method = \"playerWillDestroy\", at = @At(\"HEAD\")) private void head(Object ci) {} }",
                [true, true, true],
            ),
            // A handler selecting `box` on Block counts Block's helpers, not `Shapes.box`.
            (
                "block-box",
                "BlockBox",
                "package demo.mx; import org.spongepowered.asm.mixin.*; import org.spongepowered.asm.mixin.injection.*;
@Mixin(targets = \"net.minecraft.world.level.block.Block\") public abstract class BlockBox {
  @Inject(method = \"box\", at = @At(\"RETURN\")) private static void ret(Object ci) {} }",
                [true, false, false],
            ),
            // A static `box` added to BaseEntityBlock takes over `BaseEntityBlock.box` resolution.
            (
                "subclass-static",
                "BaseBox",
                "package demo.mx; import org.spongepowered.asm.mixin.*;
@Mixin(targets = \"net.minecraft.world.level.block.BaseEntityBlock\") public abstract class BaseBox {
  public static net.minecraft.world.phys.shapes.VoxelShape box(double a, double b, double c, double d, double e, double f) { return null; } }",
                [true, true, false],
            ),
        ];
        for (tag, name, source, want) in cases {
            let Some(jar) = mixin_jar(tag, name, source) else {
                // Gates grep for this line: a run without javac proves nothing.
                eprintln!("w1220-shape-gate: no javac, mixin cases skipped");
                return;
            };
            assert_eq!(answered(jar), *want, "{tag}");
        }
    }
}
