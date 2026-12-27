//! A handler on an unrelated gameplay method cannot change a declaration
//! or an enum domain. Accept only a single literal target on each handler,
//! with no fields, initializer, injected interface or method replacement.
use super::*;
use crate::runtime::{Annotation, AnnotationValue, game_hooks::member_annotation_values};

const INJECT: &str = "Lorg/spongepowered/asm/mixin/injection/Inject;";
const REDIRECT: &str = "Lorg/spongepowered/asm/mixin/injection/Redirect;";

fn disjoint(target: &str, annotation: &Annotation) -> bool {
    if !annotation
        .values
        .keys()
        .all(|k| matches!(k, "method" | "at" | "cancellable"))
    {
        return false;
    }
    let Some(AnnotationValue::Array(names)) = annotation.values.get("method") else {
        return false;
    };
    let [AnnotationValue::String(name)] = names.as_ref() else {
        return false;
    };
    matches!(
        (target, annotation.descriptor.as_str(), name.as_str()),
        ("net/minecraft/core/Direction", REDIRECT, "orderedByNearest")
            | (FENCE, INJECT, "connectsTo" | "isSameFence")
            | (TURTLE_EGG, INJECT, "canDestroyEgg")
    )
}

fn handlers_only(class: &ClassFile, target: &str) -> bool {
    if !class.meta.reparsable
        || class.super_name != "java/lang/Object"
        || !class.meta.interfaces.is_empty()
        || !class.fields.is_empty()
        || !matches!(class.annotations.as_slice(), [a]
            if a.descriptor == crate::runtime::MIXIN_ANNOTATION_DESCRIPTOR
                && a.values.keys().all(|k| k == "value")
                && crate::runtime::mixin_target_owners(a)==[target])
    {
        return false;
    }
    if class.pool.iter().any(|cp| {
        matches!(cp, crate::runtime::Cp::Utf8(s)
            if (s.starts_with("Lorg/spongepowered/asm/mixin/")
                || s.starts_with("Lcom/llamalad7/mixinextras/"))
                && !matches!(s.as_str(),crate::runtime::MIXIN_ANNOTATION_DESCRIPTOR | INJECT | REDIRECT
                    | "Lorg/spongepowered/asm/mixin/injection/At;"
                    // Debug descriptors on the boolean-returning gameplay handlers.
                    | "Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable;"
                    | "Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfoReturnable<Ljava/lang/Boolean;>;"))
    }) {
        return false;
    }
    let Ok((_, annotations)) = member_annotation_values(class) else {
        return false;
    };
    class.methods.iter().all(|m| {
        let tags=annotations.get(&format!("{}|{}", m.name, m.descriptor));
        if m.name=="<init>" {
            return tags.is_none() && m.descriptor=="()V" && matches!(m.code.as_deref(),
                Some([0x2a,0xb7,hi,lo,0xb1]) if class.method_site(u16::from_be_bytes([*hi,*lo])).is_ok_and(|site|
                    site.method.owner=="java/lang/Object" && site.method.name=="<init>" && site.method.descriptor=="()V"));
        }
        m.name!="<clinit>" && matches!(tags.map(Vec::as_slice), Some([a]) if disjoint(target,a))
    })
}

impl HostContext<'_, '_> {
    /// Every selected Mixin on `target` passes [`handlers_only`], or is one whose
    /// exact bytes were read to the same end ([`client_graph::gameplay_handler`]).
    pub(super) fn state_mixins_verified(&self, target: &str) -> bool {
        let Some(selected) = self.judged_mixins(target) else {
            return false;
        };
        if !self.runtime.host.block_plugins_harmless(target)
            || selected
                .iter()
                .any(|name| !self.graph_proofs(target, name).plugin_harmless)
        {
            return false;
        }
        if !self.runtime.mixed_for_proof(target) {
            return true;
        }
        // Every Mixin real Mixin weaves here, including one Decaf cannot run
        // (its constructor writes an added field, so `handlers_only` refuses it).
        self.runtime.only_class_mixins(target, &selected)
            && selected.iter().all(|name| {
                self.runtime.mixin_class(name).is_some_and(|file| {
                    handlers_only(file, target) || client_graph::gameplay_handler(target, file)
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_block_mixin_targets_exclude_constructors_and_wildcards() {
        for (target, kind, method) in [
            ("net/minecraft/core/Direction", REDIRECT, "orderedByNearest"),
            (FENCE, INJECT, "connectsTo"),
            (FENCE, INJECT, "isSameFence"),
            (TURTLE_EGG, INJECT, "canDestroyEgg"),
        ] {
            for name in [
                method,
                "<init>",
                "<clinit>",
                "createBlockStateDefinition",
                "*",
            ] {
                let tag = Annotation {
                    descriptor: kind.into(),
                    values: crate::runtime::AnnotationEntries::from([(
                        "method",
                        AnnotationValue::Array(
                            vec![AnnotationValue::String(name.into())].into_boxed_slice(),
                        ),
                    )]),
                };
                assert_eq!(disjoint(target, &tag), name == method);
            }
        }
    }
}
