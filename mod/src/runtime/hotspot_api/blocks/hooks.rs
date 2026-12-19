//! Check the session's side-, config- and plugin-selected mixins, including
//! inherited vanilla targets. A hook on a gameplay method such as playerDestroy
//! does not intercept state construction. An unresolved selector may do so.
use super::*;
use crate::runtime::{AnnotationValue, game_hooks::member_annotation_values};

const STATE_BASE: &str = "net/minecraft/world/level/block/state/BlockBehaviour$BlockStateBase";

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockHooks {
    pub graph: bool,
    pub register: bool,
}

impl BlockHooks {
    pub fn intercepted_calls(self, ctor: &MethodRef) -> usize {
        if self.graph {
            1
        } else if self.register {
            // The two specialized defaults we model make one more
            // registerDefaultState call after Block.<init> at offset 61.
            // FenceBlock invokes it at 91 and TurtleEggBlock at 42.
            1 + usize::from(matches!(ctor.owner.as_str(), FENCE | TURTLE_EGG))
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
            "registerDefaultState" => self.register = true,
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

    fn inspect(&mut self, file: &ClassFile) -> Option<()> {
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
                    self.selector(name);
                }
            }
        }
        Some(())
    }
}

impl HostContext<'_, '_> {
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
                    .and_then(|file| hooks.inspect(file))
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
