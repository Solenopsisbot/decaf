//! Exact chat carriers for the audited Fabric table. A textual marker
//! can deny a crossing. Only a typed host producer can authorize one.
use super::{
    Fail, HostKind, HostRef, JNIEnv, JObject, JObjectArray, Route, RouteKind, State, Value,
};

pub(super) const STYLE: &str = "net/minecraft/network/chat/Style";
pub(super) const TEXT_COLOR: &str = "net/minecraft/network/chat/TextColor";
const MUTABLE: &str = "net/minecraft/network/chat/MutableComponent";
const STYLE_DESC: &str = "Lnet/minecraft/network/chat/Style;";
pub(super) const COLOUR_DESC: &str = "Lnet/minecraft/network/chat/TextColor;";

pub(super) fn is_chat_handle(handle: &HostRef) -> bool {
    (handle.kind() == HostKind::GameValue
        && (handle.key().starts_with("client/style/")
            || handle.key().starts_with("client/text-color/")))
        || matches!(handle.class(), Some(STYLE | TEXT_COLOR))
}

pub(super) fn is_chat_route(route: &Route, facts: &super::Facts) -> bool {
    let member = &route.member;
    matches!(member.owner.as_str(), STYLE | TEXT_COLOR)
        || (member.owner == MUTABLE
            && facts.pinned_fabric_surface()
            && matches!(
                (member.name.as_str(), member.descriptor.as_str()),
                (
                    "withStyle",
                    "(Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/MutableComponent;"
                        | "([Lnet/minecraft/ChatFormatting;)Lnet/minecraft/network/chat/MutableComponent;"
                ) | (
                    "withColor",
                    "(I)Lnet/minecraft/network/chat/MutableComponent;"
                )
            ))
        || (matches!(
            member.owner.as_str(),
            MUTABLE | "net/minecraft/network/chat/Component"
        ) && matches!(
            (member.name.as_str(), member.descriptor.as_str()),
            (
                "setStyle" | "withStyle",
                "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/MutableComponent;"
            ) | ("getStyle", "()Lnet/minecraft/network/chat/Style;")
        ))
}

impl State {
    fn check_component_field(&mut self, env: &mut JNIEnv) -> Result<(), Fail> {
        if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            return Err(Fail::Refuse("unverified component style route".into()));
        }
        let Some(carrier) = self.carriers.get_mut(MUTABLE) else {
            return Err(Fail::Refuse("no component carrier for style".into()));
        };
        if !carrier.style_field {
            if !env
                .call_static_method(
                    "decaf/rt/Carriers",
                    "isStyledComponentShim",
                    "(Ljava/lang/Class;)Z",
                    &[super::JValue::Object(carrier.jclass.as_obj())],
                )?
                .z()?
            {
                return Err(Fail::Refuse("unaudited component style field".into()));
            }
            carrier.style_field = true;
        }
        Ok(())
    }

    /// Keep a direct edge only for a member already exposed to Java.
    /// append(String), for instance, creates its literal entirely on the
    /// host. A child may hold its parent, so never recursively encode it.
    fn component_links(&mut self, component: &HostRef) -> Result<(Vec<i64>, Vec<i64>), Fail> {
        let Some((siblings, args)) = self.backend.host().stored_component_members(component) else {
            return Ok((Vec::new(), Vec::new()));
        };
        let ids = |members: &[Value]| -> Result<Vec<i64>, Fail> {
            let mut ids = Vec::new();
            for value in members {
                let Value::Host(handle) = value else { continue };
                if handle.kind() != HostKind::Component && handle.chat_value_class().is_none() {
                    continue;
                }
                let Some(id) = self.handles.id(value) else {
                    continue;
                };
                if !matches!(self.handles.get(id), Some(Value::Host(old))
                    if old.same_object(handle) == Some(true)
                        && old.chat_value_class() == handle.chat_value_class())
                {
                    return Err(Fail::Refuse("mismatched component member".into()));
                }
                ids.push(id);
            }
            Ok(ids)
        };
        Ok((ids(siblings)?, ids(args)?))
    }

    fn component_references<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        ids: &[i64],
    ) -> Result<JObjectArray<'l>, Fail> {
        let len =
            i32::try_from(ids.len()).map_err(|_| Fail::Refuse("component member limit".into()))?;
        let members = env.new_object_array(len, "java/lang/Object", JObject::null())?;
        for (index, &id) in ids.iter().enumerate() {
            let child = self.object_for(env, id)?;
            if child.is_null() {
                return Err(Fail::Refuse("stale component member".into()));
            }
            env.set_object_array_element(&members, index as i32, &child)?;
            env.delete_local_ref(child)?;
        }
        Ok(members)
    }

    /// Mirror direct Java references on both new and reused carriers.
    /// Keep the old edges live until the replacements exist. JVM tracing
    /// then retains child styles transitively and can still collect cycles.
    pub(super) fn sync_component_style(
        &mut self,
        env: &mut JNIEnv,
        component: &HostRef,
        object: &JObject,
    ) -> Result<(), Fail> {
        // Other surfaces keep their existing JSON-only component behavior.
        // They cannot supply or obtain a typed chat value through the bridge.
        let audited = self.carriers.get(MUTABLE).is_some_and(|c| c.style_field);
        if !audited && !self.facts.pinned_fabric_surface() {
            return Ok(());
        }
        let style = self
            .backend
            .host()
            .stored_component_style(component)
            .cloned();
        let (siblings, args) = self.component_links(component)?;
        if style.is_none() && !audited && siblings.is_empty() && args.is_empty() {
            return Ok(());
        }
        self.check_component_field(env)?;
        if object.is_null()
            || !env.is_instance_of(
                object,
                <&super::JClass>::from(self.carriers[MUTABLE].jclass.as_obj()),
            )?
        {
            return Err(Fail::Refuse("invalid styled component".into()));
        }
        let style = match style {
            Some(style) => self.encode_value(env, style, STYLE_DESC)?,
            None => JObject::null(),
        };
        if !siblings.is_empty() || !args.is_empty() {
            let siblings = self.component_references(env, &siblings)?;
            let args = self.component_references(env, &args)?;
            let links = env
                .call_static_method(
                    "decaf/rt/Carriers",
                    "componentLinks",
                    "([Ljava/lang/Object;[Ljava/lang/Object;)Ljava/util/List;",
                    &[
                        super::JValue::Object(&siblings),
                        super::JValue::Object(&args),
                    ],
                )?
                .l()?;
            env.set_field(
                object,
                "siblings",
                "Ljava/util/List;",
                super::JValue::Object(&links),
            )?;
            env.delete_local_ref(links)?;
            env.delete_local_ref(args)?;
            env.delete_local_ref(siblings)?;
        }
        env.set_field(object, "style", STYLE_DESC, super::JValue::Object(&style))?;
        env.delete_local_ref(style)?;
        Ok(())
    }

    /// Validate before looking in the reverse index. In particular a
    /// stripped singleton key must never hit the trusted singleton's ID.
    pub(super) fn require_chat_value(
        &mut self,
        env: &mut JNIEnv,
        value: &Value,
        ty: &str,
    ) -> Result<Option<&'static str>, Fail> {
        let exact = match value {
            Value::Host(h) if is_chat_handle(h) => h
                .chat_value_class()
                .filter(|class| self.exact_shim_class(h) == Some(*class)),
            _ if matches!(ty, STYLE_DESC | COLOUR_DESC) => None,
            _ => return Ok(None),
        };
        let Some(class) = exact else {
            return Err(Fail::Refuse("unverified chat value".into()));
        };
        self.require_carrier(env, class, value, ty)?;
        Ok(Some(class))
    }

    pub(super) fn check_chat_route(&self, id: i32) -> Result<(), Fail> {
        if !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
            || id as usize >= self.facts.member_count()
        {
            return Err(Fail::Refuse("unverified chat route".into()));
        }
        Ok(())
    }

    // ChatFormatting still uses a text marker in the interpreter.
    // Check the real Java operand before either transport erases its
    // class, including arrays before array import and boxed scalars.
    fn check_chat_argument(
        &mut self,
        env: &mut JNIEnv,
        owner: &str,
        param: &str,
        obj: &JObject,
    ) -> Result<(), Fail> {
        let class = match param {
            "Lnet/minecraft/ChatFormatting;" => "net/minecraft/ChatFormatting",
            "[Lnet/minecraft/ChatFormatting;" => param,
            STYLE_DESC => STYLE,
            COLOUR_DESC => TEXT_COLOR,
            "Ljava/lang/Boolean;" => "java/lang/Boolean",
            "I" => "java/lang/Integer",
            _ => return Ok(()),
        };
        if obj.is_null() {
            if param == "I" {
                return Err(Fail::Refuse("null chat integer".into()));
            }
        } else if !self.is_instance_of(env, obj, class)? {
            return Err(Fail::Refuse(format!("wrong chat argument for {param}")));
        } else if owner == MUTABLE && param == "[Lnet/minecraft/ChatFormatting;" {
            // applyFormats([]) has no proven construction identity. A
            // JSON-only mutation would discard a still-reachable colour
            // and could silently turn a fresh empty style into EMPTY.
            let formats = JObjectArray::from(env.new_local_ref(obj)?);
            let count = env.get_array_length(&formats)?;
            env.delete_local_ref(formats)?;
            if count == 0 {
                return Err(Fail::Refuse(
                    "unknown empty formatting array identity".into(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_boxed_chat(
        &mut self,
        env: &mut JNIEnv,
        id: i32,
        route: &Route,
        receiver: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<(), Fail> {
        self.check_chat_route(id)?;
        if !matches!(route.member.owner.as_str(), STYLE | TEXT_COLOR) {
            self.check_component_field(env)?;
        }
        self.check_style_event_member(&route.member)?;
        if matches!(route.kind, RouteKind::Static | RouteKind::StaticField) && !receiver.is_null() {
            return Err(Fail::Refuse("static route has a receiver".into()));
        }
        let args = args.filter(|a| !a.is_null());
        let count = match args {
            Some(array) => env.get_array_length(array)? as usize,
            None => 0,
        };
        if count != route.params.len() {
            return Err(Fail::Refuse("wrong chat argument count".into()));
        }
        if let Some(args) = args {
            for (i, param) in route.params.iter().enumerate() {
                let obj = env.get_object_array_element(args, i as i32)?;
                self.check_chat_argument(env, &route.member.owner, param, &obj)?;
                env.delete_local_ref(obj)?;
            }
            self.link_style_event(env, &route.member, args)?;
        }
        Ok(())
    }

    pub(super) fn check_lane_chat(
        &mut self,
        env: &mut JNIEnv,
        id: i32,
        route: &Route,
        args: &[i64],
    ) -> Result<(), Fail> {
        self.check_chat_route(id)?;
        if !matches!(route.member.owner.as_str(), STYLE | TEXT_COLOR) {
            self.check_component_field(env)?;
        }
        self.check_style_event_member(&route.member)?;
        for (param, &arg) in route.params.iter().zip(args) {
            if arg != 0 && param.starts_with(['L', '[']) {
                let obj = self.object_for(env, arg)?;
                if obj.is_null() {
                    return Err(Fail::Refuse("stale chat argument".into()));
                }
                self.check_chat_argument(env, &route.member.owner, param, &obj)?;
                env.delete_local_ref(obj)?;
            }
        }
        Ok(())
    }
}
