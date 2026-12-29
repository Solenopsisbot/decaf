//! `new Vec3(x, y, z)` in a mod's code, and reading `x`, `y` and `z` back.
//!
//! A mod turns a shape by rebuilding its boxes from `Vec3` corners (CobbleFurnies'
//! `ShapeUtil.rotateShape`). The shim of `Vec3` counts its constructor, so every corner was unknown
//! and its read refused (`Backend::dispatch_checked`: a made-up `0.0` flattens the box). Here the
//! three `double`s that reached the constructor are kept beside the object, and a read of its
//! fields, or `x()`, `y()` and `z()`, answers them. Everything else about a `Vec3` stays with the
//! host, and so does every `Vec3` this module does not know: that read still counts and refuses.
//!
//! The numbers live in this table and never in the shim's own Java fields, which stay `0.0`:
//! `entity_data.rs` relies on those saying nothing.
//!
//! # What is recorded
//!
//! Only `Vec3(DDD)` on the pinned surface, run for an object whose class is `Vec3` itself, while
//! the launch's Mixins leave the constructor and the fields as they are
//! (`HostContext::vec3_coordinates_open`). A `Vec3` made any other way (`Vec3(Vector3fc)`, a
//! subclass, a factory, a host answer) or made while that does not hold is never known later.
//! Two Java objects never share an entry, and every alias of one object finds the same one: the
//! key is the object's handle ID, which holds its generation, and an entry leaves with its handle.
//!
//! A counted call that answers a number answers `0`, and nothing marks what the mod computes from
//! it. So once the session has counted one, no later constructor is recorded
//! (`StdHost::counted_call_gave_a_number` has the exact rule), but for the corners CobbleFurnies
//! turns its own constant boxes through, where the mod's bytecode and the frames of this very call
//! show that no other number took part (`decaf.rt.ShapeTurns`). Every other rule here still holds
//! for those.
//!
//! # When it is forgotten
//!
//! The fields are `final` in 26.3, but not under a Mixin such as Cicada's `Vec3dMixin`, whose
//! `fromVector3d` overwrites them. Decaf runs no such body, so what matters is that a mod which
//! asked for one never reads the old numbers after it. Every entry is dropped when, since the last
//! look, anything was counted or any refusal was raised, on any thread, whether or not a mod
//! caught it. That covers:
//!
//! * a counted call that may write a `Vec3` it can reach, directly or through another object;
//! * a write a class tweaker's `mutable` allows, which is counted at its site;
//! * a cast or an interface call to the interface a Mixin adds, a reflective or method-handle
//!   write, and `Bridge.putField`, all of which refuse.
//!
//! A `Math.random()` that its caller only compares (`decaf.rt.ComparedNumbers`) is left out of
//! both rules: it takes no operand and gives the mod no number to compute with. A mod thread may
//! count one at any time, so it would otherwise forget another mod's numbers or not, by chance.
//!
//! # Mod threads
//!
//! The same chance rules every other count or refusal of a mod thread: it falls between a
//! constructor and its read, or it does not. A counted call that runs no code of a mod's
//! (`io_epoch.rs` lists such members, and why) on text, numbers or the JDK's own plain data
//! reaches no `Vec3`, so from a mod thread it forgets nothing. (From the dispatch thread it still
//! does: that has one place in every launch.) The rest may have changed a `Vec3` a mod handed to
//! that thread, and a refusal skipped code that may have. Nothing shows that they did not, so the
//! entries go, and a number such a call gave ends the recording as any other.
//! When a read or a constructor is then counted for this reason alone, the report's
//! `timing_dependent` names it and the thread's call (`launch_notes.rs`): the next launch may
//! answer it. What follows from that count is not listed again.
//!
//! Two ways of asking make the JVM itself throw, with no count and no refusal: a plain `putfield`
//! of the `final` field and a call of `fromVector3d` on `Vec3`, which has no such method.
//! `ModClassLoader` puts [`written`] before both. It ends this module for the session, from any
//! thread.
//!
//! A read asks for the launch's Mixins again, so a selection that arrives late or changes takes
//! the answers with it.
use super::vec3_trace::Trace;
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

const VEC3: &str = "net/minecraft/world/phys/Vec3";

/// How often [`written`] ran in this process. A thread that may not enter the bridge can still ask
/// for a write, so this does not go through the state.
static WRITES: AtomicU64 = AtomicU64::new(0);

/// What the session knows. See the module docs.
pub(super) struct Coordinates {
    live: HashMap<i64, [f64; 3]>,
    /// The counted calls and raised refusals when `live` was last looked at.
    seen: (usize, usize),
    /// The same for mod threads alone. They are not in `seen`.
    threads: (usize, usize),
    /// A counted call has answered a number.
    number: bool,
    /// Only calls of mod threads have.
    thread_number: bool,
    /// Every counted call of mod threads when `number` was last asked for.
    thread_counts: usize,
    /// The entries that only a mod thread's call removed, and which call.
    lost: HashMap<i64, Arc<str>>,
    /// [`WRITES`] when the session opened. Another value closes the module.
    writes: u64,
    /// `--fabric-epoch-ladder`: why a call was left to the host. `None` otherwise, and never asked
    /// for an answer.
    trace: Option<Box<Trace>>,
}

impl Default for Coordinates {
    fn default() -> Self {
        Self {
            live: HashMap::new(),
            seen: (0, 0),
            threads: (0, 0),
            number: false,
            thread_number: false,
            thread_counts: 0,
            lost: HashMap::new(),
            writes: WRITES.load(Ordering::SeqCst),
            trace: None,
        }
    }
}

impl Coordinates {
    /// Forget what a call since the last look may have changed. True when there was one.
    fn look(&mut self, now: (usize, usize)) -> bool {
        let moved = self.seen != now;
        if moved {
            if let Some(trace) = &mut self.trace {
                let why = match (self.seen.0 != now.0, self.seen.1 != now.1) {
                    (true, false) => "lost_to_a_counted_call",
                    (false, true) => "lost_to_a_refusal",
                    _ => "lost_to_a_counted_call_and_a_refusal",
                };
                trace.lose(self.live.keys().copied(), why);
            }
            self.forget();
            self.seen = now;
        }
        moved
    }

    /// [`Self::look`] for what mod threads did, after it: what the dispatch thread forgot is gone
    /// in every launch.
    fn look_at_threads(&mut self, now: (usize, usize), event: impl FnOnce() -> String) -> bool {
        let moved = self.threads != now;
        if moved {
            self.threads = now;
            if let Some(trace) = &mut self.trace {
                trace.lose(self.live.keys().copied(), "lost_to_a_mod_thread");
            }
            if !self.live.is_empty() {
                let event: Arc<str> = event().into();
                self.lost
                    .extend(self.live.drain().map(|(id, _)| (id, Arc::clone(&event))));
            }
        }
        moved
    }

    fn forget(&mut self) {
        self.live.clear();
        self.lost.clear();
    }

    fn record(&mut self, id: i64, coordinates: [f64; 3]) -> bool {
        !self.number && self.record_proven(id, coordinates)
    }

    /// [`Self::record`] for three numbers no counted call can have had a part in ([`turned_corner`]).
    fn record_proven(&mut self, id: i64, coordinates: [f64; 3]) -> bool {
        let open = !self.closed();
        if open {
            self.live.insert(id, coordinates);
        }
        open
    }

    fn read(&self, id: i64, axis: usize) -> Option<f64> {
        if self.closed() {
            return None;
        }
        self.live.get(&id).map(|coordinates| coordinates[axis])
    }

    pub(super) fn released(&mut self, id: i64) {
        self.live.remove(&id);
        self.lost.remove(&id);
        if let Some(trace) = &mut self.trace {
            trace.released(id);
        }
    }

    pub(super) fn closed(&self) -> bool {
        self.writes != WRITES.load(Ordering::SeqCst)
    }

    /// Trace only: `member` is left to the host. `id` is its object, once that is known.
    fn trace_left(&mut self, member: Member, id: Option<i64>, why: &'static str) {
        if let Some(trace) = &mut self.trace {
            match member {
                Member::New => trace.not_kept(id, why, None),
                Member::Read(_) => trace.not_read(why),
            }
        }
    }

    /// Trace only: a read found no numbers for `id`.
    fn trace_unread(&mut self, id: i64) {
        let closed = self.closed();
        if let Some(trace) = &mut self.trace {
            if closed {
                trace.not_read("closed_during_the_call");
            } else {
                trace.unknown(id);
            }
        }
    }

    /// Trace only: the slot of the ladder ends, and `next` begins when there is one.
    fn trace_slot(&mut self, next: Option<&str>) {
        let closed = self.closed();
        if let Some(trace) = &mut self.trace {
            trace.end_slot(closed);
            if let Some(label) = next {
                trace.slot(label);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Member {
    New,
    Read(usize),
}

impl Member {
    /// Its word in the trace.
    fn word(self) -> &'static str {
        match self {
            Self::New => "constructor",
            Self::Read(_) => "read",
        }
    }
}

/// `route`'s place in this module: the constructor, a field, or the `final` accessor of one.
fn member(kind: RouteKind, constructor: bool, r: &MethodRef) -> Option<Member> {
    if r.owner != VEC3 {
        return None;
    }
    let axis = || ["x", "y", "z"].iter().position(|name| *name == r.name);
    match (kind, r.descriptor.as_str()) {
        (RouteKind::Virtual, "(DDD)V") if constructor && r.name == "<init>" => Some(Member::New),
        (RouteKind::InstanceField, "D") | (RouteKind::Virtual, "()D") => axis().map(Member::Read),
        _ => None,
    }
}

impl State {
    /// Keep why a `Vec3` stays unknown, for `--fabric-epoch-ladder` (`vec3_trace.rs`).
    pub(super) fn trace_vec3(&mut self, slot: &str) {
        self.vec3.trace = Some(Box::new(Trace::at(slot)));
    }

    /// Name the slot of what follows. Nothing without the trace.
    pub(crate) fn vec3_trace_slot(&mut self, label: &str) {
        self.vec3.trace_slot(Some(label));
    }

    /// The trace so far, which ends it.
    pub(super) fn take_vec3_trace(&mut self) -> Option<Trace> {
        self.vec3.trace_slot(None);
        let mut trace = *self.vec3.trace.take()?;
        let writes = self.vec3.writes;
        trace.writes = (writes, WRITES.load(Ordering::SeqCst).wrapping_sub(writes));
        Some(trace)
    }

    /// `None` leaves the call to the host, which counts it.
    pub(super) fn vec3_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        receiver: Option<&Value>,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        let Some(member) = member(route.kind, route.is_constructor, &route.member) else {
            return Ok(None);
        };
        if let Some(trace) = &mut self.vec3.trace {
            trace.asked(member.word());
        }
        let Some(receiver) = receiver else {
            self.vec3.trace_left(member, None, "no_receiver");
            return Ok(None);
        };
        // The words are for the trace. The checks and their order are the rule.
        let unmet = if self.vec3.closed() {
            Some("closed")
        } else if self.backend.host_only {
            Some("host_only")
        } else if !self.facts.pinned_fabric_surface() {
            Some("not_the_pinned_surface")
        } else if !self.routes.uses_facts(&self.facts) {
            Some("other_facts")
        } else if !java_allocated(receiver) {
            Some("not_made_by_java")
        } else if !matches!(receiver, Value::Host(h) if h.class() == Some(VEC3)) {
            Some("another_class")
        } else {
            None
        };
        if let Some(why) = unmet {
            self.vec3.trace_left(member, None, why);
            return Ok(None);
        }
        let Some(id) = self
            .handles
            .id(receiver)
            .filter(|id| self.handles.java_origin(*id))
        else {
            self.vec3.trace_left(member, None, "no_handle");
            return Ok(None);
        };
        let args = args.filter(|a| !a.is_null());
        let arity = args.map_or(Ok(0), |a| env.get_array_length(a))? as usize;
        if arity != route.params.len() {
            self.vec3.trace_left(member, Some(id), "operand_count");
            return Ok(None);
        }
        // A `Math.random()` has no operand, so it writes no `Vec3`.
        let all = self.unknown_count();
        let host = self.backend.host();
        let dispatch_compared = host.compared_on_dispatch();
        let writers = all - host.thread_total() - dispatch_compared;
        let threads = (host.thread_writers(), self.thread_raised);
        // A thread's call that writes nothing can still have answered a number.
        let thread_counts = host.thread_counts();
        let now = (writers, self.raised.len() - threads.1);
        let dispatch_moved = self.vec3.look(now);
        let threads_moved = self
            .vec3
            .look_at_threads(threads, || self.thread_event.clone());
        if dispatch_moved || threads_moved || self.vec3.thread_counts != thread_counts {
            self.vec3.thread_counts = thread_counts;
            let host = self.backend.host();
            self.vec3.number = self.vec3.number || host.counted_call_gave_a_number();
            self.vec3.thread_number = self.vec3.number && !host.dispatch_call_gave_a_number();
        }
        if self.vec3.number
            && let Some(trace) = &mut self.vec3.trace
        {
            trace.number(self.vec3.thread_number);
        }
        // After `look`: what a closed gate leaves behind must not answer once it opens.
        if let Err(why) = self.backend.model_context().vec3_coordinates_gate() {
            if let Some(trace) = &mut self.vec3.trace {
                trace.lose(self.vec3.live.keys().copied(), "lost_to_the_gate");
            }
            self.vec3.forget();
            self.vec3.trace_left(member, Some(id), why);
            return Ok(None);
        }
        let answer = match (member, args) {
            (Member::New, Some(args)) => {
                let mut coordinates = [0.0; 3];
                for (index, slot) in (0..).zip(&mut coordinates) {
                    *slot = self.record_operand(env, args, index, "D")?.d()?;
                }
                let proof = match &mut self.vec3.trace {
                    Some(trace) if self.vec3.number => Some(trace.proof()),
                    _ => None,
                };
                let mut proven = false;
                let recorded = if self.vec3.number {
                    proven = turned_corner(env)?;
                    proven && self.vec3.record_proven(id, coordinates)
                } else {
                    self.vec3.record(id, coordinates)
                };
                if let Some(trace) = &mut self.vec3.trace {
                    if recorded {
                        trace.kept(id, proven);
                    } else if self.vec3.number && !proven {
                        trace.not_kept(Some(id), "not_proven", proof);
                    } else {
                        trace.not_kept(Some(id), "closed_during_the_call", proof);
                    }
                }
                if !recorded {
                    if self.vec3.thread_number && !self.vec3.closed() {
                        self.note_lost_to_a_thread(&route.member, &self.thread_event);
                    }
                    return Ok(None);
                }
                Value::Void
            }
            (Member::Read(axis), _) => match self.vec3.read(id, axis) {
                Some(coordinate) => Value::Float(coordinate),
                None => {
                    if let Some(event) = self.vec3.lost.get(&id) {
                        self.note_lost_to_a_thread(&route.member, event);
                    }
                    self.vec3.trace_unread(id);
                    return Ok(None);
                }
            },
            (Member::New, None) => {
                self.vec3.trace_left(member, Some(id), "no_operands");
                return Ok(None);
            }
        };
        if let Some(trace) = &mut self.vec3.trace {
            trace.answered(member.word());
        }
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(answer, Arc::clone(&route.result))))
    }

    fn note_lost_to_a_thread(&self, r: &MethodRef, event: &str) {
        let what = format!("{}#{}{}", r.owner, r.name, r.descriptor);
        launch_notes::lost_to_a_thread(&what, event);
    }
}

/// Whether the constructor the bridge is answering makes a corner of a constant box that
/// CobbleFurnies' unchanged `ShapeUtil` turns, by the frames above it (`decaf.rt.ShapeTurns`).
fn turned_corner(env: &mut JNIEnv) -> Result<bool, Fail> {
    Ok(env
        .call_static_method("decaf/rt/ShapeTurns", "verified", "()Z", &[])?
        .z()?)
}

/// `Bridge.vec3Written()`, before an instruction that writes a `Vec3` on real Fabric and makes the
/// JVM throw here. The error itself is the mod's to see, as it was.
pub(super) extern "system" fn written(_: JNIEnv, _: JClass) {
    WRITES.fetch_add(1, Ordering::SeqCst);
}

/// Whether the host must not answer `r` because a mod may have overwritten a `Vec3` past the
/// bridge ([`written`], in this process): the two calls of `facade_distance.rs`, whose vector is
/// the host's and not one of [`Coordinates`]. A read of such a vector's own `x`, `y` or `z` too.
pub(super) fn closes(r: &MethodRef, receiver: Option<&Value>) -> bool {
    let center = r.owner == VEC3 && r.name == "atCenterOf";
    let distance =
        r.name == "distanceToSqr" && r.descriptor == "(Lnet/minecraft/world/phys/Vec3;)D";
    let read = r.owner == VEC3
        && matches!(r.name.as_str(), "x" | "y" | "z")
        && matches!(receiver, Some(Value::Host(h)) if h.key().starts_with("game/vec3/"));
    (center || distance || read) && WRITES.load(Ordering::SeqCst) != 0
}
