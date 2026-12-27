//! Wave 1220 P9: `VoxelShape.forAllBoxes(Shapes.DoubleLineConsumer)` on a host shape.
//!
//! 26.3's body (`javap -c`): read `getCoords` for X, Y and Z, then
//! `shape.forAllBoxes((x1, y1, z1, x2, y2, z2) -> consumer.consume(xs.getDouble(x1), ...), true)`.
//! No shape class of 26.3 overrides it. The host's port gives exactly those boxes in that order
//! (`horizon_native_java::voxel_shape_view`, pinned against the real classes by
//! `horizon-native-java/tests/voxel_shape_oracle.rs`), so the bridge hands each one to the mod's
//! consumer through the JVM's own dispatch, with the state released (the consumer is mod code
//! and usually calls `Shapes.or`/`Shapes.box` back through the bridge). An exception the consumer
//! throws ends the loop and reaches the caller unchanged, as in the real loop.
//!
//! Answered only when the host's shape answers are open for this call (selected Mixins:
//! `horizon_native_java`'s `voxel_shape_gate`) and the consumer is not null (real code throws
//! `NullPointerException` only once a box exists; the host counts that case instead).
//!
//! The varargs `Shapes.or(VoxelShape, VoxelShape...)` (`State::shape_union`) reaches the host's
//! shape model without `HostSession::dispatch`, where the gate sits, so it asks the gate itself
//! ([`State::shape_union_gate`], the P9 review's P1-2) and about its answer
//! ([`State::shape_union_handout`]).

use super::*;

const VOXEL_SHAPE: &str = "net/minecraft/world/phys/shapes/VoxelShape";
const FOR_ALL_BOXES: &str = "(Lnet/minecraft/world/phys/shapes/Shapes$DoubleLineConsumer;)V";

pub(crate) struct Call<'l> {
    consumer: JObject<'l>,
    boxes: Vec<[f64; 6]>,
}

impl<'l> Call<'l> {
    pub(super) fn run(self, env: &mut JNIEnv<'l>) -> Result<JObject<'l>, Fail> {
        for [x1, y1, z1, x2, y2, z2] in self.boxes {
            env.call_method(
                &self.consumer,
                "consume",
                "(DDDDDD)V",
                &[
                    JValue::Double(x1),
                    JValue::Double(y1),
                    JValue::Double(z1),
                    JValue::Double(x2),
                    JValue::Double(y2),
                    JValue::Double(z2),
                ],
            )?;
        }
        Ok(JObject::null())
    }
}

impl State {
    pub(super) fn voxel_shape_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let r = &route.member;
        if r.owner != VOXEL_SHAPE
            || r.name != "forAllBoxes"
            || r.descriptor != FOR_ALL_BOXES
            || route.kind != RouteKind::Virtual
            || !self.facts.pinned_fabric_surface()
            || !self.routes.uses_facts(&self.facts)
        {
            return Ok(None);
        }
        let (Some(shape), Some(args)) = (receiver, args.filter(|a| !a.is_null())) else {
            return Ok(None);
        };
        if env.get_array_length(args)? != 1 {
            return Ok(None);
        }
        let consumer = env.get_object_array_element(args, 0)?;
        if consumer.is_null() {
            return Ok(None);
        }
        let Some(boxes) = self.backend.model_context().shape_boxes(r, shape) else {
            return Ok(None);
        };
        self.backend.host_calls += 1;
        Ok(Some(Produced::VoxelShape(Call { consumer, boxes })))
    }
}

impl State {
    /// Wave 1220 P9 review P1-2: count the varargs `Shapes.or` call `r` when the host's shape
    /// answers are closed for it (`horizon_native_java`'s `voxel_shape_gate`), before any
    /// operand is read: under lithium's or creativecore's `ShapesMixin` the real join runs their
    /// code, not the vanilla port `StdHost::voxel_shape_or_array` answers with.
    pub(super) fn shape_union_gate(&mut self, r: &MethodRef) -> Result<(), Fail> {
        if self.backend.model_context().shape_answer_open(r) {
            return Ok(());
        }
        self.backend.host_calls += 1;
        Err(self.count_shape_union(r))
    }

    /// The answer of `r` past that gate, counted instead when a selected Mixin may make it another
    /// shape: `HostSession::dispatch`'s check, which this path does not pass.
    pub(super) fn shape_union_handout(
        &mut self,
        r: &MethodRef,
        shape: Value,
    ) -> Result<Value, Fail> {
        if self.backend.model_context().shape_handout_open(r, &shape) {
            return Ok(shape);
        }
        Err(self.count_shape_union(r))
    }

    fn count_shape_union(&mut self, r: &MethodRef) -> Fail {
        match self.backend.model_context().record_unknown_host_call(r) {
            Ok(()) => Fail::Counted,
            Err(error) => native_fail(error),
        }
    }
}
