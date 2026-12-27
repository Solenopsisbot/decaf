//! `CustomData.of(tag)` for a `CompoundTag` the mod built itself and filled with `putInt` only.
//!
//! Naturalist gives its duck bucket a default component this way: `new CompoundTag()`,
//! `putInt("Age", -24000)`, `CustomData.of(tag)`, `Item$Properties.component(..., data)`. The tag's
//! contents are the mod's own (`decaf.rt.CompoundTags`), but `putInt` used to send the tag to the
//! host, which never had them. Both calls counted, and `component` refused the unknown value.
//!
//! In 26.3 `putInt` is `tags.put(key, IntTag.valueOf(value))`, and `of` is
//! `new CustomData(tag.copy())`, where `IntTag.copy()` is the `IntTag` itself. So the data holds
//! the same keys and numbers, and nothing the mod does to the tag later reaches it. The tag does
//! not cross to the host for this and stays known.
//!
//! Both answers need the launch's Mixins to leave those bodies' results as they are
//! (`HostContext::own_tag_ints_open`). `putInt` also needs a number that is the mod's own: a
//! counted call answers a made-up `0` that nothing marks, so once one has answered a number no
//! later `putInt` is kept (`StdHost::counted_call_gave_a_number`).
//!
//! Everything else takes its route and counts: an empty tag (the real answer is a new object, the
//! model's is `EMPTY`), a tag with any other entry, one whose contents are unknown, a null. What
//! `component` does with the data is not decided here, and still counts what it leaves out.
use super::*;
use horizon_native_java::{Nbt, NbtCompound};

/// `putInt`'s number in [`COMPOUND_TAG_OPS`].
pub(super) const PUT_INT: jint = 10;
pub(super) const CUSTOM_DATA: &str = "net/minecraft/world/item/component/CustomData";

/// Whether a counted call has answered a number, asked again only when another one counted.
#[derive(Default)]
pub(super) struct Numbers {
    seen: usize,
    counted: bool,
}

fn custom_data_of(kind: RouteKind, r: &MethodRef) -> bool {
    kind == RouteKind::Static
        && r.owner == CUSTOM_DATA
        && r.name == "of"
        && r.descriptor
            == "(Lnet/minecraft/nbt/CompoundTag;)Lnet/minecraft/world/item/component/CustomData;"
}

impl State {
    /// Whether an `int` a mod puts in its own tag now may be kept.
    pub(super) fn keeps_own_tag_ints(&mut self) -> Result<bool, Fail> {
        if self.backend.host_only {
            return Ok(false);
        }
        self.ensure_models_bound()?;
        let now = self.backend.host().unknown_host_call_count();
        if !self.own_tag_ints.counted && self.own_tag_ints.seen != now {
            self.own_tag_ints.seen = now;
            self.own_tag_ints.counted = self.backend.host().counted_call_gave_a_number();
        }
        Ok(!self.own_tag_ints.counted && self.backend.model_context().own_tag_ints_open())
    }

    /// `None` leaves the call to the host, which counts it.
    pub(super) fn own_custom_data_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !custom_data_of(route.kind, &route.member) || !recv.is_null() || self.backend.host_only {
            return Ok(None);
        }
        let Some(args) = args.filter(|a| !a.is_null()) else {
            return Ok(None);
        };
        if env.get_array_length(args)? != 1 || !self.backend.model_context().own_tag_ints_open() {
            return Ok(None);
        }
        let tag = env.get_object_array_element(args, 0)?;
        let entries: JObjectArray = env
            .call_static_method(
                COMPOUND_TAGS_RUNTIME,
                "ints",
                "(Ljava/lang/Object;)[Ljava/lang/Object;",
                &[JValue::Object(&tag)],
            )?
            .l()?
            .into();
        env.delete_local_ref(tag)?;
        if entries.is_null() {
            return Ok(None);
        }
        let mut data = NbtCompound::new();
        for index in (0..env.get_array_length(&entries)?).step_by(2) {
            let key = JString::from(env.get_object_array_element(&entries, index)?);
            let number = env.get_object_array_element(&entries, index + 1)?;
            // The model's keys are UTF-8. A key that is not stays the host's to count.
            let Ok(name) = string_value(env, &key) else {
                return Ok(None);
            };
            let value = env.call_method(&number, "intValue", "()I", &[])?.i()?;
            data.insert(name, Nbt::Int(value));
            env.delete_local_ref(key)?;
            env.delete_local_ref(number)?;
        }
        env.delete_local_ref(entries)?;
        let Some(answer) = self.backend.host().new_own_custom_data(data) else {
            return Ok(None);
        };
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(answer, Arc::clone(&route.result))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_static_factory_is_answered() {
        let of = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let descriptor =
            "(Lnet/minecraft/nbt/CompoundTag;)Lnet/minecraft/world/item/component/CustomData;";
        assert!(custom_data_of(
            RouteKind::Static,
            &of(CUSTOM_DATA, "of", descriptor)
        ));
        for (kind, r) in [
            (RouteKind::Virtual, of(CUSTOM_DATA, "of", descriptor)),
            (RouteKind::Static, of("demo/CustomData", "of", descriptor)),
            (RouteKind::Static, of(CUSTOM_DATA, "copy", descriptor)),
            (RouteKind::Static, of(CUSTOM_DATA, "of", "()V")),
        ] {
            assert!(!custom_data_of(kind, &r), "{r:?}");
        }
    }
}
