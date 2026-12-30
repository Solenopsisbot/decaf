//! What a click-to-copy text needs of Java (Kiwi's `KUtil.clickToCopy`), run by the `call` native
//! with no bridge state borrowed, on the pinned Fabric surface only.
//!
//! * **`MutableComponent.withStyle(UnaryOperator)`**, which in 26.3 is
//!   `setStyle(operator.apply(getStyle())); return this`. The host's model can't run a Java
//!   lambda, so the call was counted. Here the three calls run as that body makes them, and each
//!   shim call goes through its own route, with all its checks (`chat_values`).
//! * **`ClickEvent.CopyToClipboard` and `HoverEvent.ShowText`**: the constructor and the record's
//!   `value`, `equals`, `hashCode` and `toString`, on the shim's own field
//!   (`decaf.rt.ChatEvents`). `action()` and the codecs keep their routes.
//!
//! Anything else takes its route and is counted, as before: another surface, a selected Mixin that
//! may change one of these methods, a null operator or value, a placeholder.
//!
//! **An event in a style.** `Style.withClickEvent` and `withHoverEvent` run on the host, which
//! holds a typed event ([`StdHost::chat_event`]). [`State::link_style_event`] makes one from the
//! mod's object as that call comes in and gives it the object's handle, so `getClickEvent()`
//! answers that very object. An event it can't read stays the mod's object, which the host counts.
//!
//! Handles are weak, so Java holds the edges: component -> style (`chat_values`), style -> event
//! ([`State::style_links`]), and event -> hover text, the record's own field. When all of them are
//! collected while the host still keeps the component, [`State::encode_chat_event`] makes the
//! event again. Nobody can then have the first one to compare it with.

use super::*;

const MUTABLE: &str = "net/minecraft/network/chat/MutableComponent";
const COPY_TO_CLIPBOARD: &str = "net/minecraft/network/chat/ClickEvent$CopyToClipboard";
const SHOW_TEXT: &str = "net/minecraft/network/chat/HoverEvent$ShowText";
const STYLE_DESC: &str = "Lnet/minecraft/network/chat/Style;";
const STRING_DESC: &str = "Ljava/lang/String;";
const COMPONENT_DESC: &str = "Lnet/minecraft/network/chat/Component;";
const WITH_STYLE: &str =
    "(Ljava/util/function/UnaryOperator;)Lnet/minecraft/network/chat/MutableComponent;";
const GET_STYLE: &str = "()Lnet/minecraft/network/chat/Style;";
const SET_STYLE: &str =
    "(Lnet/minecraft/network/chat/Style;)Lnet/minecraft/network/chat/MutableComponent;";
const RUNTIME: &str = "decaf/rt/ChatEvents";
const CLICK_DESC: &str = "Lnet/minecraft/network/chat/ClickEvent;";
const HOVER_DESC: &str = "Lnet/minecraft/network/chat/HoverEvent;";
/// What the host's key of each event starts with. A key alone proves nothing.
pub(super) const COPY_KEY: &str = "client/click-event/copy/";
pub(super) const SHOW_KEY: &str = "client/hover-event/text/";

/// The `Style` members that take or answer an event or an insertion, each with the field it is
/// about and that field's type.
const STYLE_MEMBERS: [(&str, &str, &str); 6] = [
    ("withClickEvent", "clickEvent", CLICK_DESC),
    ("getClickEvent", "clickEvent", CLICK_DESC),
    ("withHoverEvent", "hoverEvent", HOVER_DESC),
    ("getHoverEvent", "hoverEvent", HOVER_DESC),
    ("withInsertion", "insertion", STRING_DESC),
    ("getInsertion", "insertion", STRING_DESC),
];
/// What each `with*` of [`STYLE_MEMBERS`] ends with.
const CHECK_EMPTY: (&str, &str) = (
    "checkEmptyAfterChange",
    "(Lnet/minecraft/network/chat/Style;Ljava/lang/Object;Ljava/lang/Object;)Lnet/minecraft/network/chat/Style;",
);

/// Each event class and its `value`'s type.
const EVENTS: [(&str, &str); 2] = [
    (COPY_TO_CLIPBOARD, STRING_DESC),
    (SHOW_TEXT, COMPONENT_DESC),
];
/// `decaf.rt.ChatEvents`'s number for `equals`, the one read with an argument.
const EQUALS: jint = 1;
/// The other members `decaf.rt.ChatEvents` runs, with its number for each. A `None` descriptor is
/// the accessor's, which answers the event's own `value` type.
pub(super) const READS: [(&str, Option<&str>, jint); 4] = [
    ("value", None, 0),
    ("equals", Some("(Ljava/lang/Object;)Z"), EQUALS),
    ("hashCode", Some("()I"), 2),
    ("toString", Some("()Ljava/lang/String;"), 3),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FastChat {
    WithStyle,
    /// An event's constructor.
    Init,
    /// An event's member, by its [`READS`] number.
    Read(jint),
}

/// What an event a mod made holds.
#[derive(Clone, Debug)]
pub(super) enum ChatEvent {
    CopyToClipboard(String),
    /// The live component: a later `append` or `withStyle` on it shows in the event, as in Java.
    ShowText(Value),
}

/// Whether `value` is a click or hover event of the host's, or a key that spells one.
pub(super) fn is_chat_event(value: &Value) -> bool {
    matches!(value, Value::Host(h) if h.kind() == HostKind::GameValue
        && (h.key().starts_with(COPY_KEY) || h.key().starts_with(SHOW_KEY)))
}

/// The declared rows [`fast`] answers. For the pinned surface only.
pub(super) fn fast_rows(routes: &Routes) -> Vec<(i32, FastChat)> {
    let mut rows = Vec::new();
    let mut add = |owner: &str, name: &str, descriptor: &str, op| {
        if let Some(id) = routes.declared(owner, name, descriptor)
            && routes.kind(id) == Some(RouteKind::Virtual)
        {
            rows.push((id, op));
        }
    };
    add(MUTABLE, "withStyle", WITH_STYLE, FastChat::WithStyle);
    for (owner, ty) in EVENTS {
        add(owner, "<init>", &format!("({ty})V"), FastChat::Init);
        for (name, descriptor, op) in READS {
            let accessor = format!("(){ty}");
            let descriptor = descriptor.unwrap_or(&accessor);
            add(owner, name, descriptor, FastChat::Read(op));
        }
    }
    rows
}

/// The call's answer, or null with its exception pending. `None` when the call takes its route:
/// nothing ran or changed then, and no exception is pending.
pub(super) fn fast<'l>(
    env: &mut JNIEnv<'l>,
    id: jint,
    op: FastChat,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Option<jobject> {
    crate::hotspot::native::boundary(env, Some(std::ptr::null_mut()), |env| {
        match answer(env, id, op, recv, args) {
            Ok(answer) => answer.map(JObject::into_raw),
            // A Java exception of the operator's, or of a call it made, stays pending.
            Err(fail) => {
                native_failure(env, fail, |s| s.member_text(id));
                Some(std::ptr::null_mut())
            }
        }
    })
}

fn answer<'l>(
    env: &mut JNIEnv<'l>,
    id: jint,
    op: FastChat,
    recv: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<Option<JObject<'l>>, Fail> {
    let arity = match op {
        FastChat::WithStyle | FastChat::Init | FastChat::Read(EQUALS) => 1,
        FastChat::Read(_) => 0,
    };
    if recv.is_null() || args.is_null() || env.get_array_length(args)? != arity {
        return Ok(None);
    }
    let Some(session) = retrying(env, |state, _| state.admits_chat_call(id))? else {
        return Ok(None);
    };
    match op {
        FastChat::WithStyle => with_style(env, id, session, recv, args),
        FastChat::Init => {
            // Read once: the array is the caller's.
            let value = env.get_object_array_element(args, 0)?;
            let admitted = env
                .call_static_method(
                    RUNTIME,
                    "admits",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                    &[JValue::Object(recv), JValue::Object(&value)],
                )?
                .z()?;
            if !admitted {
                return Ok(None);
            }
            // `admits` checked the class, so one of the two has this field.
            let copies = env.is_instance_of(recv, COPY_TO_CLIPBOARD)?;
            let ty = if copies { STRING_DESC } else { COMPONENT_DESC };
            env.set_field(recv, "value", ty, JValue::Object(&value))?;
            Ok(Some(JObject::null()))
        }
        FastChat::Read(op) => {
            let answer = env
                .call_static_method(
                    RUNTIME,
                    "call",
                    "(ILjava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                    &[JValue::Int(op), JValue::Object(recv), JValue::Object(args)],
                )?
                .l()?;
            // The runtime hands back the argument array itself for a call it does not answer.
            Ok((!env.is_same_object(&answer, args)?).then_some(answer))
        }
    }
}

/// `setStyle(operator.apply(getStyle()))`, which answers the component itself. An exception
/// anywhere propagates, and the style is then unchanged: only `setStyle` changes it.
fn with_style<'l>(
    env: &mut JNIEnv<'l>,
    id: jint,
    session: u64,
    component: &JObject<'l>,
    args: &JObjectArray<'l>,
) -> Result<Option<JObject<'l>>, Fail> {
    let operator = env.get_object_array_element(args, 0)?;
    if operator.is_null() || !env.is_instance_of(&operator, "java/util/function/UnaryOperator")? {
        return Ok(None);
    }
    retrying(env, |state, env| {
        state.refuse_if_placeholder_jobject(env, &operator)
    })?;
    let style = env
        .call_method(component, "getStyle", GET_STYLE, &[])?
        .l()?;
    // The operator must never see a style the host does not know.
    retrying(env, |state, env| {
        let value = state.decode_value(env, &style, STYLE_DESC)?;
        match placeholder_call(&value) {
            Some(call) => Err(Fail::Placeholder(call)),
            None if matches!(&value, Value::Host(h) if h.chat_value_class() == Some(STYLE)) => {
                Ok(())
            }
            None => Err(Fail::Refuse("unverified style for an operator".into())),
        }
    })?;
    let next = env
        .call_method(
            &operator,
            "apply",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            &[JValue::Object(&style)],
        )?
        .l()?;
    // The operator may have done anything, so ask again.
    retrying(env, |state, env| {
        if state.admits_chat_call(id)? != Some(session) {
            return Err(Fail::Refuse("style operator crossed sessions".into()));
        }
        state.refuse_if_placeholder_jobject(env, &next)?;
        // 26.3 stores a null and throws for another class. The host has no such style.
        if next.is_null() || !state.is_instance_of(env, &next, STYLE)? {
            return Err(Fail::Refuse("style operator answered no Style".into()));
        }
        Ok(())
    })?;
    let answer = env
        .call_method(component, "setStyle", SET_STYLE, &[JValue::Object(&next)])?
        .l()?;
    Ok(Some(answer))
}

impl State {
    /// The session, when route `id` is one of [`fast_rows`]' and runs as in 26.3 here: the pinned
    /// surface, and no selected Mixin that may change what the member runs or reads.
    pub(super) fn admits_chat_call(&mut self, id: jint) -> Result<Option<u64>, Fail> {
        self.ensure_models_bound()?;
        let Some(route) = self.admit_route(id, None)? else {
            return Ok(None);
        };
        if self.backend.host_only
            || route.kind != RouteKind::Virtual
            || self.check_chat_route(id).is_err()
        {
            return Ok(None);
        }
        let member = &route.member;
        let host = self.backend.host();
        let exact = if member.owner == MUTABLE {
            [
                ("withStyle", WITH_STYLE),
                ("getStyle", GET_STYLE),
                ("setStyle", SET_STYLE),
            ]
            .iter()
            .all(|(name, descriptor)| host.game_method_exact(MUTABLE, name, descriptor))
        } else {
            EVENTS.iter().any(|&(owner, ty)| {
                owner == member.owner
                    && host.game_method_exact(owner, &member.name, &member.descriptor)
                    && host.game_final_field_kept(owner, "value", ty)
            })
        };
        Ok(exact.then_some(self.session_id))
    }

    /// What `event` holds, if it is a [`ChatEvent`] a mod made and nothing may have changed it.
    /// `None` for anything else, which the caller must count. Runs no mod code.
    pub(super) fn chat_event(
        &mut self,
        env: &mut JNIEnv,
        event: &JObject,
    ) -> Result<Option<ChatEvent>, Fail> {
        if event.is_null()
            || self.backend.host_only
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let value = env
            .call_static_method(
                RUNTIME,
                "value",
                "(Ljava/lang/Object;)Ljava/lang/Object;",
                &[JValue::Object(event)],
            )?
            .l()?;
        if value.is_null() {
            return Ok(None);
        }
        let copies = self.is_instance_of(env, event, COPY_TO_CLIPBOARD)?;
        let (owner, ty) = EVENTS[usize::from(!copies)];
        let host = self.backend.host();
        if !host.game_method_exact(owner, "<init>", &format!("({ty})V"))
            || !host.game_final_field_kept(owner, "value", ty)
        {
            return Ok(None);
        }
        let event = match self.decode_value(env, &value, ty)? {
            Value::Ref(Some(text)) if copies => Some(ChatEvent::CopyToClipboard(text)),
            // A mod's own `Component` has no text the host can read.
            Value::Host(h) if !copies && h.kind() == HostKind::Component => {
                Some(ChatEvent::ShowText(Value::Host(h)))
            }
            _ => None,
        };
        env.delete_local_ref(value)?;
        Ok(event)
    }

    /// Count and refuse a [`STYLE_MEMBERS`] call that a selected Mixin may change: the host
    /// answers them as 26.3 does, and checks none.
    pub(super) fn check_style_event_member(&mut self, member: &MethodRef) -> Result<(), Fail> {
        if member.owner != STYLE {
            return Ok(());
        }
        let Some((name, field, ty)) = STYLE_MEMBERS
            .into_iter()
            .find(|(name, ..)| *name == member.name)
        else {
            return Ok(());
        };
        let host = self.backend.host();
        let exact = host.game_method_exact(STYLE, name, &member.descriptor)
            && host.game_final_field_kept(STYLE, field, ty)
            && (name.starts_with("get")
                || host.game_method_exact(STYLE, CHECK_EMPTY.0, CHECK_EMPTY.1));
        if exact {
            return Ok(());
        }
        self.backend.host_calls += 1;
        self.backend.record_counted_member(member)?;
        Err(Fail::Counted)
    }

    /// Before `Style.withClickEvent` or `withHoverEvent` decodes its argument: give the mod's event
    /// its typed host value. An event that already stands for a value keeps it, so one that crossed
    /// some other way first (its own `action()`, which is counted) stays unknown, as does every
    /// event [`Self::chat_event`] or the host won't take. The host then counts the call.
    pub(super) fn link_style_event(
        &mut self,
        env: &mut JNIEnv,
        member: &MethodRef,
        args: &JObjectArray,
    ) -> Result<(), Fail> {
        if member.owner != STYLE
            || !matches!(member.name.as_str(), "withClickEvent" | "withHoverEvent")
        {
            return Ok(());
        }
        let event = env.get_object_array_element(args, 0)?;
        let ((owner, ty), value) = match self.chat_event(env, &event)? {
            Some(ChatEvent::CopyToClipboard(text)) => (EVENTS[0], Value::Ref(Some(text))),
            Some(ChatEvent::ShowText(text)) => (EVENTS[1], text),
            None => return Ok(()),
        };
        let init = MethodRef {
            owner: owner.into(),
            name: "<init>".into(),
            descriptor: format!("({ty})V"),
        };
        if let Some(typed) = self.backend.host().chat_event(&init, &[value]) {
            let code =
                match self.upcall(env, Upcall::Describe, &[JValue::Object(&event).as_jni()])? {
                    Answer::Long(code) => code,
                    Answer::Object(_) => return Err(Fail::Jni),
                };
            if code == MINT_REQUEST {
                self.adopt(env, &event, typed)?;
            }
        }
        env.delete_local_ref(event)?;
        Ok(())
    }

    /// The Java objects `style`'s shim must hold, as field, descriptor and object.
    pub(super) fn style_links<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        style: &HostRef,
    ) -> Result<Vec<(&'static str, &'static str, JObject<'l>)>, Fail> {
        let mut links = Vec::new();
        for (field, descriptor, held) in [
            ("color", chat_values::COLOUR_DESC, style.style_colour()),
            ("clickEvent", CLICK_DESC, style.style_click()),
            ("hoverEvent", HOVER_DESC, style.style_hover()),
        ] {
            if let Some(held) = held {
                let object = self.encode_value(env, Value::Host(held.clone()), descriptor)?;
                links.push((field, descriptor, object));
            }
        }
        Ok(links)
    }

    /// The live Java object that stands for `value`, a chat value or a component.
    pub(super) fn live_chat_object<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: &Value,
    ) -> Result<Option<JObject<'l>>, Fail> {
        let Some(id) = self.handles.id(value) else {
            return Ok(None);
        };
        let object = self.object_for(env, id)?;
        if object.is_null() {
            return Ok(None);
        }
        let same = matches!((value, self.handles.get(id)), (Value::Host(new), Some(Value::Host(old)))
            if new.same_object(old) == Some(true)
                && new.chat_value_class() == old.chat_value_class());
        if !same {
            return Err(Fail::Refuse("unresolved chat value identity".into()));
        }
        Ok(Some(object))
    }

    /// The Java object of an event ([`is_chat_event`]): the one it was made from while that lives,
    /// else a new record with the same value.
    pub(super) fn encode_chat_event<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: &Value,
        ty: &str,
    ) -> Result<JObject<'l>, Fail> {
        let refuse = || Fail::Refuse("unverified chat event".into());
        let Value::Host(event) = value else {
            return Err(refuse());
        };
        let class = event.chat_value_class();
        let Some((owner, value_ty)) = EVENTS.into_iter().find(|(owner, _)| Some(*owner) == class)
        else {
            return Err(refuse());
        };
        if !self.facts.pinned_fabric_surface() || !self.routes.uses_facts(&self.facts) {
            return Err(refuse());
        }
        let object = match self.live_chat_object(env, value)? {
            Some(object) => object,
            None => {
                let origin = event.origin();
                let nested = self.chat_events_in_progress.contains(&origin);
                self.chat_events_in_progress.push(origin);
                let held = self.chat_event_value(env, event, nested);
                self.chat_events_in_progress.pop();
                let held = held?;
                // A hover text whose own style has this event made it meanwhile.
                match self.live_chat_object(env, value)? {
                    Some(object) => object,
                    None => self.new_chat_event(env, value, owner, value_ty, &held)?,
                }
            }
        };
        let declared = ty
            .strip_prefix('L')
            .and_then(|t| t.strip_suffix(';'))
            .unwrap_or(ty);
        if !self.is_instance_of(env, &object, owner)?
            || !self.is_instance_of(env, &object, declared)?
        {
            return Err(Fail::Refuse(format!("{owner} does not implement {ty}")));
        }
        Ok(object)
    }

    /// What `event`'s record holds. `nested` while the same event is being made further up: its
    /// hover text exists by then and is having its style set, so it is taken as it is.
    fn chat_event_value<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        event: &HostRef,
        nested: bool,
    ) -> Result<JObject<'l>, Fail> {
        if let Some(text) = event.key().strip_prefix(COPY_KEY) {
            return Ok(env.new_string(text)?.into());
        }
        let Some(shown) = event.hover_component().cloned() else {
            return Err(Fail::Refuse("unverified chat event".into()));
        };
        if nested {
            return self
                .live_chat_object(env, &shown)?
                .ok_or_else(|| Fail::Refuse("unresolved hover text".into()));
        }
        self.encode_value(env, shown, COMPONENT_DESC)
    }

    /// A new record for `value`. A mod has constructed one of its class before, or there would be
    /// no such event, so allocating runs no initializer.
    fn new_chat_event<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        value: &Value,
        owner: &str,
        value_ty: &str,
        held: &JObject<'l>,
    ) -> Result<JObject<'l>, Fail> {
        let class = env.find_class(owner)?;
        let object = env.alloc_object(&class)?;
        env.delete_local_ref(class)?;
        // Checks the pinned bytes of the class too.
        if !env
            .call_static_method(
                RUNTIME,
                "admits",
                "(Ljava/lang/Object;Ljava/lang/Object;)Z",
                &[JValue::Object(&object), JValue::Object(held)],
            )?
            .z()?
        {
            return Err(Fail::Refuse(format!("unaudited chat event shim {owner}")));
        }
        env.set_field(&object, "value", value_ty, JValue::Object(held))?;
        self.adopt(env, &object, value.clone())?;
        Ok(object)
    }
}
