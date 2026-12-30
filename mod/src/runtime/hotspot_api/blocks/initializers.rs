//! Code woven into constructors and class initializers. An effect summary alone
//! cannot exclude an exception (even `throw null` has an empty summary).
use super::*;
use crate::runtime::mixin_handlers::{Effects, Walked};

impl HostContext<'_, '_> {
    /// JVMS 5.5: initializing a class initializes every superinterface
    /// declaring a default method, even behind a marker interface. Never
    /// execute these bodies. A possible initializer needs a separate proof.
    pub(super) fn prove_interface_initialization(&self, mixin: &ClassFile) -> Option<()> {
        let mut seen = std::collections::BTreeMap::new();
        for name in selected::MixinInterfaces::read(mixin)?.added() {
            self.prove_interface_tree(name, &mut seen)?;
        }
        Some(())
    }

    fn prove_interface_tree(
        &self,
        name: &str,
        seen: &mut std::collections::BTreeMap<String, bool>,
    ) -> Option<()> {
        if let Some(done) = seen.get(name) {
            return done.then_some(());
        }
        let rt = &self.runtime;
        if seen.len() >= crate::runtime::MAX_SUPERCLASS_WALK
            || rt.mixed_for_proof(name)
            || !rt.host.pack_mixin_configs(name).is_empty()
            || matches!(rt.host.game_mixins(), crate::runtime::GameMixins::Selected(s) if !s.on(name).is_empty())
        {
            return None;
        }
        seen.insert(name.to_owned(), false);
        // A live launch must use its own winner at every depth. Missing,
        // conflicting or malformed evidence cannot fall back to a jar or
        // to the offline JDK table.
        let launch = match rt.host.game_mixins() {
            crate::runtime::GameMixins::Selected(s) => s.launch_classes.as_ref(),
            _ => None,
        };
        let facts = match launch {
            Some(classes) => Some(classes.interfaces.get(name)?.clone()),
            None => rt.interface_facts(name),
        };
        if let Some(facts) = facts {
            if facts.default_initializer {
                return None;
            }
            for parent in &facts.parents {
                self.prove_interface_tree(parent, seen)?;
            }
        } else {
            // The JDK table proves marker interfaces, but does not record
            // <clinit>. A JDK default without further evidence must count.
            let row = crate::runtime::jdk_interface_methods::interface(name)?;
            if row.has_concrete_instance_method() {
                return None;
            }
            for parent in &row.superinterfaces {
                self.prove_interface_tree(parent, seen)?;
            }
        }
        seen.insert(name.to_owned(), true);
        Some(())
    }
}

/// Sponge 0.17.5 ClassInfo.Field reads *visible* @Unique. attachFields
/// renames a conflicting non-public unique field, but can discard a public
/// field and still apply its initializer to the target's existing field.
pub(super) fn unique(file: &ClassFile, name: &str, desc: &str) -> bool {
    if !file.meta.reparsable
        || !file
            .fields
            .iter()
            .any(|f| f.name == name && f.descriptor == desc && f.access & 1 == 0)
    {
        return false;
    }
    let tags = file.field_annotations(name, desc);
    tags.iter()
        .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Unique;")
        && !tags
            .iter()
            .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Shadow;")
}

/// The effects of a member that was read, returns normally, and reads, creates and initializes
/// nothing.
pub(super) fn bounded(walked: &Walked) -> Option<&Effects> {
    walked.read().ok().filter(|e| {
        !e.stops && e.initializes.is_empty() && e.instances.is_empty() && e.reads.is_empty()
    })
}

/// Only a delegating super call (not copied by Mixin), then zero or more
/// literal stores and a return. No handlers, branches, reads, calls or even
/// arithmetic. The only possible receivers are this and the initializing class.
/// A constructor that only throws ([`never_merged`]) also passes.
pub(super) fn constant(file: &ClassFile, m: &Method) -> Option<()> {
    let is_static = m.name == "<clinit>";
    if !file.meta.reparsable
        || (m.access & 8 != 0) != is_static
        || !file
            .exception_handlers(&m.name, &m.descriptor)
            .ok()?
            .is_empty()
    {
        return None;
    }
    let mut code = m.code.as_deref()?;
    if !is_static {
        code = code.strip_prefix(&[0x2a])?;
        // The super call is not copied into the target. Axiom's
        // BlockState Mixin passes three null references here. Like the
        // reference loads, aconst_null has no effect outside the call.
        let args = code;
        while matches!(code.first(), Some(0x01 | 0x2a..=0x2d)) {
            code = &code[1..];
        }
        let args = &args[..args.len() - code.len()];
        let site = file.method_site(index(&mut code, 0xb7)?).ok()?;
        if site.method.owner != file.super_name || site.method.name != "<init>" {
            return None;
        }
        if args.contains(&0x01) {
            let parameters = crate::runtime::descriptor_arguments(&site.method.descriptor);
            if parameters.len() != args.len()
                || parameters.iter().any(|d| !d.starts_with(['L', '[']))
            {
                return None;
            }
        }
        if never_merged(file, code) {
            return Some(());
        }
    }
    while code != [0xb1] {
        if !is_static {
            code = code.strip_prefix(&[0x2a])?;
        }
        let len = match code.first()? {
            0x01..=0x0f => 1,
            0x10 => 2,
            0x11 => 3,
            _ => return None,
        };
        code = code.get(len..)?;
        let field = file
            .field_ref_cached(index(&mut code, if is_static { 0xb3 } else { 0xb5 })?)
            .ok()?;
        if field.owner != file.name
            || !unique(file, &field.name, &field.descriptor)
            || !file.fields.iter().any(|f| {
                f.name == field.name
                    && f.descriptor == field.descriptor
                    && f.is_static() == is_static
            })
        {
            return None;
        }
    }
    Some(())
}

/// Whether `m` is a constructor of a Mixin that Mixin merges nothing of ([`never_merged`]).
pub(super) fn merges_nothing(file: &ClassFile, m: &Method) -> bool {
    const LENGTH: usize = 8;
    m.name == "<init>"
        && constant(file, m).is_some()
        && m.code.as_deref().is_some_and(|code| {
            code.len()
                .checked_sub(LENGTH)
                .is_some_and(|at| never_merged(file, &code[at..]))
        })
}

/// `throw new UnsupportedOperationException();` as everything after the super
/// call: the constructor of Axiom's `special_place/MixinDoublePlantBlock`,
/// which exists only so that the Mixin can extend `Block`. The throw never
/// reaches the target. Sponge 0.8.7 (javap): `Constructor.getRange` sets the
/// range's end only at a RETURN, `InsnRange.isValid` refuses an end of 0, and
/// `MixinTargetContext.findInitialiser` then has no initialiser to merge.
/// Never ask this of `<clinit>`, whose body is merged whole.
fn never_merged(file: &ClassFile, mut code: &[u8]) -> bool {
    const THROWN: &str = "java/lang/UnsupportedOperationException";
    let mut check = || {
        if crate::runtime::class_name(&file.pool, index(&mut code, 0xbb)?).ok()? != THROWN {
            return None;
        }
        code = code.strip_prefix(&[0x59])?;
        let init = &file.method_site(index(&mut code, 0xb7)?).ok()?.method;
        (init.owner == THROWN
            && init.name == "<init>"
            && init.descriptor == "()V"
            && code == [0xbf])
        .then_some(())
    };
    check().is_some()
}

pub(super) fn pinned(class: &ClassFile, hash: &str) -> bool {
    class.meta.reparsable
        && hash.len() == 64
        && sha256::class_sha256(class)
            .iter()
            .enumerate()
            .all(|(i, &b)| u8::from_str_radix(&hash[i * 2..i * 2 + 2], 16) == Ok(b))
}

pub(super) fn untouched(ctx: &HostContext<'_, '_>, name: &str) -> bool {
    ctx.runtime.host.pack_mixin_configs(name).is_empty()
        && !matches!(ctx.runtime.host.game_mixins(), crate::runtime::GameMixins::Selected(s) if !s.on(name).is_empty())
        && !ctx.runtime.mixed_for_proof(name)
        && ctx.judged_mixins(name).is_some_and(|ms| ms.is_empty())
}

/// Exact 26.3 Block shape caches, the only non-literal initializers admitted.
/// Neither field is declared by Block (javap -p). Never infer safety from
/// invokedynamic or from the cache class or field name alone.
pub(super) fn block_cache(ctx: &HostContext<'_, '_>, target: &str, file: &ClassFile) -> bool {
    if target != BLOCK_CLASS || ctx.runtime.host.is_neoforge_game_classes() {
        return false;
    }
    let helper = |name: &str, hash: &str| {
        untouched(ctx, name)
            && ctx
                .runtime
                .class(name)
                .is_some_and(|c| c.name == name && pinned(c, hash))
    };
    // C2ME 0.4.2-alpha.0.126: Supplier bootstrap, ThreadLocal.withInitial,
    // putstatic c2me$full_cube_shape_cache_tl. The supplier is not invoked.
    if pinned(
        file,
        "76c0685c56154666d189f852db83629a82a7d9655f7e80c90910c2b19f3a0a27",
    ) {
        return helper(
            "com/ishland/c2me/opts/worldgen/vanilla/mixin/tlcache/MixinBlock$1",
            "b73af3ca2f12e06c550266e3943f6748e24cd2676696c84277e9e988f375bc2b",
        );
    }
    // Lithium 0.26.5: new Object2BooleanCacheTable(512, predicate),
    // putstatic FULL_CUBE_CACHE. The constructor calls only Object.<init>
    // and Mth.smallestEncompassingPowerOfTwo(512) (=512), allocates a
    // Node[512] and fills its own fields. No class initializer or callback.
    pinned(
        file,
        "8654a6e22283780aee139a7a03e79a06d10d99af8c590e3cba06aee438d48b71",
    ) && !ctx.runtime.linked.contains_key(MTH)
        && (untouched(ctx, MTH)
            || (lithium_sine_only(ctx)
                && untouched(
                    ctx,
                    "net/caffeinemc/mods/lithium/common/util/math/CompactSineLUT",
                )))
        && helper(
            "net/caffeinemc/mods/lithium/common/util/collections/Object2BooleanCacheTable",
            "6b11770dd1edb2c4a4b579d1e9288e11985a982e03cdc9f57c2967a8fd47c2a2",
        )
        && helper(
            "net/caffeinemc/mods/lithium/common/util/collections/Object2BooleanCacheTable$Node",
            "8ab32cfe11bc3f998c8d0dd65a78bc87dbd905ab76aad79650554ebb691c7b61",
        )
}

const MTH: &str = "net/minecraft/util/Mth";

/// Lithium 0.26.5 changes sin/cos and replaces SIN at the end of <clinit>.
/// It leaves smallestEncompassingPowerOfTwo intact. Require the graph scan's
/// proof of both files and agreement with the launch about the entire target.
fn lithium_sine_only(ctx: &HostContext<'_, '_>) -> bool {
    const SINE: &str = "net/caffeinemc/mods/lithium/mixin/math/sine_lut/MthMixin";
    let host = &*ctx.runtime.host;
    let crate::runtime::GameMixins::Selected(selection) = host.game_mixins() else {
        return false;
    };
    let [only] = selection.on(MTH) else {
        return false;
    };
    only.summary.mixin == SINE
        && host.array_cache_proven(MTH, SINE)
        && ctx
            .mixin_selection(MTH)
            .is_some_and(|s| s.certain && matches!(s.mixins.as_slice(), [row] if row.name == SINE))
        && host
            .pack_mixin_configs(MTH)
            .iter()
            .all(|(label, unknown)| !unknown && *label == format!("{}:{SINE}", only.mod_id))
}

/// Direction.<clinit> (javap 26.3) passes a fresh, non-null, exact Vec3i
/// in slot 9 of all six constructor calls. No other local or receiver
/// is proved safe. Check the bytecode as well as the allowed calls: an
/// effects set cannot distinguish vector.getX() from ((Vec3i)null).getX().
pub(super) fn direction_cache(file: &ClassFile, m: &Method) -> Option<()> {
    const DESC: &str = "(Ljava/lang/String;IIIILjava/lang/String;Lnet/minecraft/core/Direction$AxisDirection;Lnet/minecraft/core/Direction$Axis;Lnet/minecraft/core/Vec3i;Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V";
    if !file.meta.reparsable
        || m.access != 2
        || m.descriptor != DESC
        || !file
            .exception_handlers(&m.name, &m.descriptor)
            .ok()?
            .is_empty()
    {
        return None;
    }
    let mut code = m.code.as_deref()?;
    while code != [0xb1] {
        code = code.strip_prefix(&[0x2a, 0x19, 9])?;
        let getter = &file.method_site(index(&mut code, 0xb6)?).ok()?.method;
        let field = file.field_ref_cached(index(&mut code, 0xb5)?).ok()?;
        // Lithium 0.26.5 declares these private fields without @Unique.
        // None of the three exists on 26.3 Direction (javap -p).
        if getter.owner != bases::VEC3I
            || getter.descriptor != "()I"
            || !matches!(getter.name.as_str(), "getX" | "getY" | "getZ")
            || field.owner != file.name
            || field.descriptor != "I"
            || !file
                .fields
                .iter()
                .any(|f| f.name == field.name && f.descriptor == "I" && f.access == 2)
            || !(matches!(field.name.as_str(), "offsetX" | "offsetY" | "offsetZ")
                || unique(file, &field.name, "I"))
        {
            return None;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::mixin_handlers::testing::javac_release;

    #[test]
    fn null_reference_arguments_end_at_the_super_call() {
        let Some(classes) = javac_release(
            "21",
            "block-super-null",
            &[(
                "demo/Probes.java",
                r#"
            package demo;
            class Base { Base(Object a, String[] b, Object[] c) {} }
            class Pure extends Base { Pure(){ super(null, null, null); } }
            class Load extends Base { Load(Object a){ super(a, null, null); } }
            class Effect extends Base {
                static Object effect(){ throw new Error(); }
                Effect(){ super(effect(), null, null); }
            }
            class Store extends Base {
                Object owner;
                Store(){ super(null, null, null); owner = null; }
            }
            class Wrong extends Base {
                Wrong(){ super(null, new String[0], null); }
            }
        "#,
            )],
        ) else {
            return;
        };
        for (class, descriptor, ok) in [
            ("Pure", "()V", true),
            ("Load", "(Ljava/lang/Object;)V", true),
            ("Effect", "()V", false),
            ("Store", "()V", false),
            ("Wrong", "()V", false),
        ] {
            let file = ClassFile::parse(&classes[&format!("demo/{class}")]).unwrap();
            let ctor = file.method("<init>", descriptor).unwrap();
            assert_eq!(constant(&file, ctor).is_some(), ok, "{class}");
        }
    }

    #[test]
    fn a_constructor_that_only_throws_merges_nothing() {
        let Some(classes) = javac_release(
            "21",
            "block-super-throw",
            &[(
                "demo/Probes.java",
                r#"
            package demo;
            class Base { Base(Object a) {} }
            class Throws extends Base {
                Throws(Object a){ super(a); throw new UnsupportedOperationException(); }
            }
            class Message extends Base {
                Message(Object a){ super(a); throw new UnsupportedOperationException("x"); }
            }
            class Other extends Base {
                Other(Object a){ super(a); throw new IllegalStateException(); }
            }
            class Stores extends Base {
                Object owner;
                Stores(Object a){ super(a); owner = null; throw new UnsupportedOperationException(); }
            }
            class Branches extends Base {
                Branches(Object a){ super(a); if (a == null) throw new UnsupportedOperationException(); }
            }
            class Catches extends Base {
                Catches(Object a){
                    super(a);
                    try { throw new UnsupportedOperationException(); } catch (RuntimeException e) {}
                }
            }
            class Static {
                static { if (true) throw new UnsupportedOperationException(); }
            }
        "#,
            )],
        ) else {
            return;
        };
        for (class, ok) in [
            ("Throws", true),
            ("Message", false),
            ("Other", false),
            ("Stores", false),
            ("Branches", false),
            ("Catches", false),
        ] {
            let file = ClassFile::parse(&classes[&format!("demo/{class}")]).unwrap();
            let ctor = file.method("<init>", "(Ljava/lang/Object;)V").unwrap();
            assert_eq!(constant(&file, ctor).is_some(), ok, "{class}");
        }
        // Mixin merges a static initializer whole: its throw would run.
        let file = ClassFile::parse(&classes["demo/Static"]).unwrap();
        let clinit = file.method("<clinit>", "()V").unwrap();
        assert!(constant(&file, clinit).is_none());
    }
}
