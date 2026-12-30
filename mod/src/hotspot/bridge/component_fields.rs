//! A mod registrar can capture UUIDUtil.CODEC in a lambda before the
//! persistent setter. The read remains counted. Verify the exact live
//! field identity, then use the same private canonical model input as
//! the adjacent field/setter path. No Java codec operation is exposed.
use super::*;

const UUID_CODEC: &str = "net/minecraft/core/UUIDUtil#CODECLcom/mojang/serialization/Codec;";

impl State {
    pub(super) fn captured_component_codec(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        builder: &Value,
        codec: &Value,
    ) -> Result<Option<Value>, Fail> {
        if route.member.name != "persistent"
            || route.member.owner != COMPONENT_BUILDER
            || route.kind != RouteKind::Virtual
            || !matches!(route.keeps, Keeps::BuilderCodec)
            || placeholder_call(codec).as_deref() != Some(UUID_CODEC)
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || self.backend.host_only
            || !matches!(builder,Value::Host(h) if h.kind()==HostKind::JarObject && h.class()==Some(COMPONENT_BUILDER))
            || java_allocated(builder)
        {
            return Ok(None);
        }
        let Some(id) = self.handles.id(codec) else {
            return Ok(None);
        };
        let field = self.object_for(env, id)?;
        if field.is_null()
            || !env
                .call_static_method(
                    "decaf/rt/DfuCodecs",
                    "admittedCodecField",
                    "(Ljava/lang/Object;Z)Z",
                    &[JValue::Object(&field), JValue::Bool(0)],
                )?
                .z()?
        {
            return Ok(None);
        }
        let Some(id) = self.routes.static_field(
            "net/minecraft/core/UUIDUtil",
            "CODEC",
            "Lcom/mojang/serialization/Codec;",
        ) else {
            return Ok(None);
        };
        let read = Arc::clone(self.route(id)?);
        if !self.backend.admits(&read, None) {
            return Ok(None);
        }
        let value = self.backend.dispatch(&read, None, &[], &[])?;
        if matches!(&value,Value::Host(h) if h.kind()==HostKind::OpaqueCodec && h.class()==Some("com/mojang/serialization/Codec$2") && h.canonical() && self.backend.host().is_strongly_reachable_handle(h))
        {
            return Ok(Some(value));
        }
        Err(Fail::Refuse("unverified captured UUID codec".into()))
    }
}
