//! Check the session's side-, config- and plugin-selected mixins, including
//! inherited vanilla targets. A hook on a gameplay method such as playerDestroy
//! does not intercept state construction. An unresolved selector may do so.
use super::*;
use crate::runtime::{AnnotationValue, game_hooks::member_annotation_values};

const STATE_BASE: &str = "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct BlockHooks {
    pub graph: bool,
    pub register: bool,
    pub(crate) conditional_property: Option<String>,
}

impl BlockHooks {
    pub fn intercepted_calls(&self, ctor: &MethodRef) -> usize {
        if self.graph {
            1
        } else if self.register {
            // 26.3 javap: Block.<init> at 61, then these constructors
            // at 91, 42, 35, 22, 90, 30 and 29 respectively.
            1 + usize::from(matches!(
                ctor.owner.as_str(),
                FENCE
                    | TURTLE_EGG
                    | "net/minecraft/world/level/block/SlabBlock"
                    | "net/minecraft/world/level/block/RotatedPillarBlock"
                    | "net/minecraft/world/level/block/WallBlock"
                    | "net/minecraft/world/level/block/CropBlock"
                    | "net/minecraft/world/level/block/SnowLayerBlock"
            ))
        } else {
            0
        }
    }

    fn selector(&mut self, raw: &str) {
        // Only simple names and literal method descriptors. Qualified,
        // dynamic, wildcard, slice-like or remapped forms fail closed.
        let name = raw.split('(').next().unwrap_or_default();
        if name.is_empty()
            || raw.contains(['*', '{', '}', '@', '|'])
            || !(matches!(name, "<init>" | "<clinit>")
                || name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')))
        {
            self.graph = true;
            return;
        }
        match name {
            "registerDefaultState" => {
                self.register = true;
                self.conditional_property = None;
            }
            "<init>"
            | "<clinit>"
            | "createBlockStateDefinition"
            | "getStateDefinition"
            | "defaultBlockState"
            | "add"
            | "validateProperty"
            | "create"
            | "createSingletonState"
            | "createSinglePropertyStates"
            | "createMultiPropertyStates"
            | "emptyNeighbors"
            | "initializeNeighbors"
            | "any"
            | "getOwner"
            | "getBlock"
            | "valueIndex"
            | "hasProperty"
            | "setValue"
            | "trySetValue"
            | "setValueInternal"
            | "lambda$createMultiPropertyStates$0" => self.graph = true,
            _ => {}
        }
    }

    fn inspect(&mut self, ctx: &HostContext<'_, '_>, target: &str, file: &ClassFile) -> Option<()> {
        if !file.meta.reparsable {
            return None;
        }
        let (_, annotations) = member_annotation_values(file).ok()?;
        for m in &file.methods {
            if m.name == "<init>" {
                // A plain super call contributes no field initializer.
                let code = m.code.as_deref()?;
                let (loads, call) = code.split_at_checked(code.len().checked_sub(4)?)?;
                let [0xb7, hi, lo, 0xb1] = call else {
                    return None;
                };
                let site = file.method_site(u16::from_be_bytes([*hi, *lo])).ok()?;
                if loads.first() != Some(&0x2a)
                    || !loads.iter().all(|b| matches!(b, 0x2a..=0x2d))
                    || site.method.owner != file.super_name
                    || site.method.name != "<init>"
                {
                    return None;
                }
                continue;
            }
            let tags = annotations
                .get(&format!("{}|{}", m.name, m.descriptor))
                .map_or(&[][..], Vec::as_slice);
            if !tags
                .iter()
                .any(|a| a.descriptor == "Lorg/spongepowered/asm/mixin/Shadow;")
            {
                // Covers @Overwrite and unannotated methods merged by name.
                self.selector(&m.name);
            }
            for tag in tags {
                let ty = tag.descriptor.as_str();
                if !ty.starts_with("Lorg/spongepowered/asm/mixin/injection/")
                    && !ty.starts_with("Lcom/llamalad7/mixinextras/injector/")
                {
                    continue;
                }
                if tag.values.contains_key("target") {
                    return None;
                }
                let AnnotationValue::Array(names) = tag.values.get("method")? else {
                    return None;
                };
                if names.is_empty() {
                    return None;
                }
                for value in names.iter() {
                    let AnnotationValue::String(name) = value else {
                        return None;
                    };
                    if !self.register && target == BLOCK_CLASS && name == "registerDefaultState" {
                        self.register = true;
                        self.conditional_property = ctx.return_guard(file, m, tag);
                    } else {
                        self.selector(name);
                    }
                }
            }
        }
        Some(())
    }
}

impl HostContext<'_, '_> {
    // Count every injected write. Separately prove what the unhooked
    // getter can observe *before* an explicit write. A sole non-cancellable
    // RETURN handler of the form "if (!state.hasProperty(P)) return;"
    // cannot have written the field on that branch. Never execute the
    // handler, resolve P in Java, or assume identity from a matching name.
    fn return_guard(
        &self,
        file: &ClassFile,
        method: &Method,
        tag: &crate::runtime::Annotation,
    ) -> Option<String> {
        if tag.descriptor != "Lorg/spongepowered/asm/mixin/injection/Inject;"
            || tag.values.keys().count() != 2
            || method.access != 2
            || method.descriptor
                != "(Lnet/minecraft/world/level/block/state/BlockState;Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V"
            || !file
                .exception_handlers(&method.name, &method.descriptor)
                .ok()?
                .is_empty()
        {
            return None;
        }
        let AnnotationValue::Array(points) = tag.values.get("at")? else {
            return None;
        };
        let [AnnotationValue::Annotation(point)] = points.as_ref() else {
            return None;
        };
        if point.descriptor != "Lorg/spongepowered/asm/mixin/injection/At;"
            || point.values.keys().count() != 1
            || !matches!(point.values.get("value"), Some(AnnotationValue::String(v)) if v=="RETURN")
        {
            return None;
        }
        let mut code = method.code.as_deref()?.strip_prefix(&[0x2b])?;
        let field = file.field_ref_cached(index(&mut code, 0xb2)?).ok()?;
        let read = &file.method_site(index(&mut code, 0xb6)?).ok()?.method;
        let jump = usize::from(index(&mut code, 0x99)?);
        if read.owner != STATE
            || read.name != "hasProperty"
            || read.descriptor != "(Lnet/minecraft/world/level/block/state/properties/Property;)Z"
            || jump != code.len() + 2
            || code.last() != Some(&0xb1)
        {
            return None;
        }
        self.literal_property_name(field)
    }

    // A single fresh integer property stored by the declaring interface's
    // entire initializer. With an absent name there can be no alias to it.
    fn literal_property_name(&self, field: &MethodRef) -> Option<String> {
        const INTEGER: &str = "net/minecraft/world/level/block/state/properties/IntegerProperty";
        let source = self.runtime.class(&field.owner)?;
        if !source.meta.reparsable
            || source.name != field.owner
            || source.access_flags()? & 0x200 == 0
            || self.runtime.has_mixin_for_target(&field.owner)
            || self.runtime.has_mixin_for_target(INTEGER)
            || field.descriptor != format!("L{INTEGER};")
            || !source.fields.iter().any(|f| {
                f.access == 0x19 && f.name == field.name && f.descriptor == field.descriptor
            })
            || !source
                .exception_handlers("<clinit>", "()V")
                .ok()?
                .is_empty()
        {
            return None;
        }
        let [
            0x12,
            text,
            0x03,
            0x10,
            1..=127,
            0xb8,
            a,
            b,
            0xb3,
            c,
            d,
            0xb1,
        ] = source.method("<clinit>", "()V")?.code.as_deref()?
        else {
            return None;
        };
        let create = &source
            .method_site(u16::from_be_bytes([*a, *b]))
            .ok()?
            .method;
        if create.owner != INTEGER
            || create.name != "create"
            || create.descriptor != format!("(Ljava/lang/String;II)L{INTEGER};")
            || source.field_ref_cached(u16::from_be_bytes([*c, *d])).ok()? != field
        {
            return None;
        }
        let crate::runtime::Cp::String(i) = source.pool.get(usize::from(*text))? else {
            return None;
        };
        let crate::runtime::Cp::Utf8(name) = source.pool.get(usize::from(*i))? else {
            return None;
        };
        (!name.is_empty() && name.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'))
            .then(|| name.to_string())
    }

    /// A direct vanilla allocation has no superclass entry for the owner
    /// itself. Always include it alongside the actual JVM superclass chain.
    pub fn block_hooks(
        &mut self,
        ctor: &MethodRef,
        bases: &[String],
    ) -> Result<BlockHooks, NativeError> {
        let mut hooks = BlockHooks::default();
        for target in std::iter::once(ctor.owner.as_str())
            .chain(
                bases
                    .iter()
                    .map(String::as_str)
                    .filter(|&b| b != ctor.owner),
            )
            .chain([BUILDER, DEFINITION, HOLDER, STATE_BASE, STATE])
        {
            for name in self.runtime.mixins_targeting(target) {
                if self
                    .runtime
                    .class(name)
                    .and_then(|file| hooks.inspect(self, target, file))
                    .is_none()
                {
                    hooks.graph = true;
                }
            }
        }
        if hooks.graph {
            self.record_unknown_host_call(ctor)?;
        } else {
            for _ in 0..hooks.intercepted_calls(ctor) {
                self.record_unknown_host_call(&MethodRef {
                    owner: BLOCK_CLASS.into(),
                    name: "registerDefaultState".into(),
                    descriptor: format!("({STATE_DESC})V"),
                })?;
            }
        }
        Ok(hooks)
    }
}
