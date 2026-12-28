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
//! counted call answers a made-up `0` that nothing marks, so once one has answered a number
//! (`StdHost::counted_call_gave_a_number`) a later `putInt` is kept only when the mod's code pushes
//! its key and number as constants, on a tag the same method made (`decaf.rt.TagLiterals`). The
//! number may be `DyeColor.getId()` of a constant the code names there or in the call of that
//! method, as Naturalist's snail shell has it, while `State::dye_ids_open` says that `getId` is
//! answered exactly. `of` a
//! tag that holds such a number must be proven by the same code, to hold exactly what it holds: a
//! `putInt` the mod skipped over that `0` would not be seen here. Both proofs read the mod's
//! bytes as they were defined, after Mixin.
//!
//! Everything else takes its route and counts: an empty tag (the real answer is a new object, the
//! model's is `EMPTY`), a tag with any other entry, one whose contents are unknown, a null. What
//! `component` does with the data is not decided here, and still counts what it leaves out.
use super::*;
use horizon_native_java::{Nbt, NbtCompound};

/// `putInt`'s number in [`COMPOUND_TAG_OPS`].
pub(super) const PUT_INT: jint = 10;
/// `putInt` that is kept only as a proven constant. No row has it.
const PUT_INT_LITERAL: jint = 11;
/// The same, or the proven id of a dye constant. No row has it.
const PUT_INT_PROVEN: jint = 12;
pub(super) const CUSTOM_DATA: &str = "net/minecraft/world/item/component/CustomData";

/// Whether a counted call has answered a number, asked again only when another one counted.
#[derive(Default)]
pub(super) struct Numbers {
    seen: usize,
    counted: bool,
    /// Only calls of mod threads have, so the next launch may still keep the number.
    thread: bool,
    thread_seen: usize,
}

fn custom_data_of(kind: RouteKind, r: &MethodRef) -> bool {
    kind == RouteKind::Static
        && r.owner == CUSTOM_DATA
        && r.name == "of"
        && r.descriptor
            == "(Lnet/minecraft/nbt/CompoundTag;)Lnet/minecraft/world/item/component/CustomData;"
}

impl State {
    /// How `decaf.rt.CompoundTags` may keep an `int` a mod puts in its own tag now: `None` when
    /// it may not.
    pub(super) fn own_tag_int_op(&mut self) -> Result<Option<jint>, Fail> {
        if self.backend.host_only {
            return Ok(None);
        }
        self.ensure_models_bound()?;
        let now = self.backend.host().unknown_host_call_count();
        if !self.own_tag_ints.counted && self.own_tag_ints.seen != now {
            self.own_tag_ints.seen = now;
            self.own_tag_ints.counted = self.backend.host().counted_call_gave_a_number();
        }
        if self.own_tag_ints.counted && self.own_tag_ints.thread_seen != now {
            self.own_tag_ints.thread_seen = now;
            self.own_tag_ints.thread = !self.backend.host().dispatch_call_gave_a_number();
        }
        if !self.backend.model_context().own_tag_ints_open() {
            return Ok(None);
        }
        Ok(Some(if !self.own_tag_ints.counted {
            PUT_INT
        } else if self.dye_ids_open() {
            PUT_INT_PROVEN
        } else {
            PUT_INT_LITERAL
        }))
    }

    /// A `putInt` with this `op` was not kept. One that needs a proof only because of a mod
    /// thread's number is noted: the next launch may keep it.
    pub(super) fn own_tag_int_left(&mut self, op: jint) -> Result<(), Fail> {
        if matches!(op, PUT_INT_LITERAL | PUT_INT_PROVEN) && self.own_tag_ints.thread {
            launch_notes::lost_to_a_thread(
                "net/minecraft/nbt/CompoundTag#putInt(Ljava/lang/String;I)V",
                &self.thread_event,
            );
        }
        Ok(())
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
        let dye_ids = self.dye_ids_open();
        let tag = env.get_object_array_element(args, 0)?;
        let entries: JObjectArray = env
            .call_static_method(
                COMPOUND_TAGS_RUNTIME,
                "ints",
                "(Ljava/lang/Object;Z)[Ljava/lang/Object;",
                &[JValue::Object(&tag), JValue::Bool(dye_ids.into())],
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
    fn the_proof_ops_are_the_runtimes_and_no_routes() {
        let source = include_str!("../../java/decaf/rt/CompoundTags.java");
        for (name, op) in [
            ("PUT_INT_LITERAL", PUT_INT_LITERAL),
            ("PUT_INT_PROVEN", PUT_INT_PROVEN),
        ] {
            let line = format!("static final int {name} = {op};");
            assert!(source.contains(&line), "{line}");
            assert!(COMPOUND_TAG_OPS.iter().all(|row| row.2 != op));
        }
    }

    /// `TagLiterals` reads an id as the constant's place in its list.
    #[test]
    fn the_proofs_dyes_are_in_id_order() {
        let source = include_str!("../../java/decaf/rt/TagLiterals.java");
        let (_, list) = source.split_once("DYES = List.of(").unwrap();
        let (list, _) = list.split_once(");").unwrap();
        let listed: Vec<_> = list
            .split(',')
            .map(|name| name.trim().trim_matches('"'))
            .collect();
        let dyes: Vec<_> = StdHost::DYE_COMPONENTS.iter().map(|d| d.0).collect();
        assert_eq!(listed, dyes);
    }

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
