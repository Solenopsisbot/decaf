//! Whether a `Vec3` a mod builds from three known numbers still holds them in this launch.
//!
//! 26.3's `Vec3(DDD)` is `Object.<init>` and one `putfield` each for `x`, `y` and `z`, all three
//! `public final`; its `x()`, `y()` and `z()` are `final` and return those fields (`javap -c -p`
//! of the pinned server). decaf-hotspot's `bridge/vec3_values.rs` stands for exactly that, and
//! asks here before it records or reads a number, because a selected Mixin can change either.
//!
//! The answer is yes only when the launch's Mixins on `Vec3` are all known, no config plugin of
//! theirs may edit the class, the selection has not changed since it was read, and each of them is
//! one of two things:
//!
//! * an interface of getters and invokers (`voxel_shape_gate::only_adds_accessors`);
//! * [`CICADA`], by the SHA-256 of the class file this launch gives real Mixin.
//!
//! Cicada 0.15.3's `Vec3dMixin` has no handler and an empty constructor, so building and reading a
//! `Vec3` stay as they were. It also adds `fromVector3d`, which overwrites the three fields (they
//! are `@Mutable` there) of the `Vec3` it is called on. Decaf weaves no Mixin into a game class, so
//! no caller gets that body: `vec3_values.rs` says what each way of asking for it does to the
//! numbers. Any other content under that name, or any other Mixin on `Vec3`, closes the gate.
use super::HostContext;
use super::blocks::sha256::sha256;
use crate::runtime::voxel_shape_gate::only_adds_accessors;
use crate::runtime::{GameMixins, StdHost};

const VEC3: &str = "net/minecraft/world/phys/Vec3";
/// The one writing Mixin that was read, and the interface it adds.
const CICADA: &str = "nl/enjarai/cicada/mixin/Vec3dMixin";
const CICADA_DUCK: &str = "nl/enjarai/cicada/util/duck/ConvertibleVec3d";
pub(crate) const CICADA_SHA256: [u8; 32] = [
    0xca, 0x95, 0x33, 0xdc, 0x26, 0x0b, 0x7c, 0xa5, 0x4f, 0xc1, 0x04, 0x3c, 0xab, 0xb7, 0xac, 0xfb,
    0x59, 0xf3, 0xd8, 0xe1, 0x41, 0x49, 0x16, 0x30, 0x6c, 0x17, 0xe8, 0x4b, 0x8e, 0x7e, 0xff, 0xb5,
];

impl HostContext<'_, '_> {
    /// See the module docs. Asked for every constructor and every read: a selection that arrives
    /// or changes in between closes it for a `Vec3` built before.
    pub fn vec3_coordinates_open(&self) -> bool {
        self.vec3_coordinates_gate().is_ok()
    }

    /// [`Self::vec3_coordinates_open`], or the first check that closes it, for
    /// `--fabric-epoch-ladder`. A caller decides by `is_ok` alone.
    pub fn vec3_coordinates_gate(&self) -> Result<(), &'static str> {
        let host = &*self.runtime.host;
        // `None` while the selection is pending, incomplete for `Vec3`, or no longer the one read.
        let Some(edits) = host.possible_mixins(VEC3) else {
            return Err("gate_selection_unknown");
        };
        let GameMixins::Selected(selection) = host.game_mixins() else {
            // No launch handed a selection over: the runtime's own index is all there is.
            return if self.runtime.proof_mixins_targeting(VEC3).is_empty() {
                Ok(())
            } else {
                Err("gate_runtime_index_has_a_mixin")
            };
        };
        if !host.target_unedited(VEC3) {
            return Err("gate_plugin_may_edit");
        }
        edits.iter().try_for_each(|edit| {
            let mixin = edit.summary.mixin.as_str();
            let Some(classes) = &selection.launch_classes else {
                return Err("gate_no_launch_classes");
            };
            let Some((digest, _)) = classes.mixins.get(mixin) else {
                return Err("gate_mixin_file_unknown");
            };
            if mixin == CICADA {
                // Making a `Vec3` initializes an added interface that has default methods.
                if *digest != CICADA_SHA256 {
                    return Err("gate_known_mixin_changed");
                }
                return if classes
                    .interfaces
                    .get(CICADA_DUCK)
                    .is_some_and(|duck| duck.parents.is_empty() && !duck.default_initializer)
                {
                    Ok(())
                } else {
                    Err("gate_known_mixin_interface")
                };
            }
            if self
                .runtime
                .mixin_class(mixin)
                .is_some_and(|file| sha256(&file.raw) == *digest && only_adds_accessors(file))
            {
                Ok(())
            } else {
                Err("gate_another_mixin")
            }
        })
    }
}

impl StdHost {
    /// Whether `mixin` is the one writing Mixin this module read, by its name and its file. Its
    /// `fromVector3d` runs only where a mod calls it, which Decaf refuses.
    pub(crate) fn vec3_writer_known(&self, mixin: &str) -> bool {
        mixin == CICADA && self.launch_mixin_is(CICADA, &CICADA_SHA256)
    }

    /// Whether a counted call gave the mod a number: the neutral `0`, which nothing marks as made
    /// up, so a number the mod computes later may rest on it. A `boolean` is not one (a branch on
    /// it chooses between the mod's own numbers), nor is how much a `java.io` or `java.nio` call
    /// moved, nor a field of `Vec3`, whose counted read never returns. A value that may give a number
    /// counts too ([`Self::note_counted_value`]). Nor is a `Math.random()`
    /// that the calling method only compares ([`Self::note_compared_number`]).
    pub fn counted_call_gave_a_number(&self) -> bool {
        self.counted_value_answered
            || self.unknown_host_calls.iter().any(|(key, count)| {
                gave_a_number(key) && !(key == RANDOM && *count <= self.unknown_host_calls.compared)
            })
    }

    /// The call counted next answers a value the mod can use, not a placeholder, and the reference
    /// launch's differs: a temporary file's random name. Every number the mod computes later may
    /// rest on it (a length, a hash, a comparison, a parsed digit), so this is what a counted number
    /// is to every model that records one.
    pub fn note_counted_value(&mut self) {
        self.counted_value_answered = true;
        self.counted_numeric_answered = true;
    }

    /// The next counted call is a `Math.random()` whose number its caller only compares, by a
    /// proof over the caller's bytecode. It chooses between the mod's own numbers, as a `boolean`
    /// does, and is part of none.
    pub fn note_compared_number(&mut self) {
        self.unknown_host_calls.compared += 1;
        if self.unknown_host_calls.on_thread {
            self.unknown_host_calls.thread.compared += 1;
        }
    }

    /// How many calls [`Self::note_compared_number`] announced. Such a call has no operand, so it
    /// cannot write an object of the mod's either.
    pub fn compared_numbers(&self) -> usize {
        self.unknown_host_calls.compared
    }

    /// Whether the calls counted from now on are a mod thread's. The embedder says it each time a
    /// thread takes the session.
    pub fn count_for_mod_thread(&mut self, thread: bool) {
        self.unknown_host_calls.on_thread = thread;
    }

    /// How many calls mod threads counted.
    pub fn thread_total(&self) -> usize {
        self.unknown_host_calls.thread.total
    }

    /// [`Self::compared_numbers`] without those of mod threads.
    pub fn compared_on_dispatch(&self) -> usize {
        self.unknown_host_calls.compared - self.unknown_host_calls.thread.compared
    }

    /// How many calls mod threads counted, those of [`Self::note_compared_number`] left out.
    pub fn thread_counts(&self) -> usize {
        self.unknown_host_calls.thread.total - self.unknown_host_calls.thread.compared
    }

    /// [`Self::thread_counts`] without the calls that could not write an object of a mod's.
    pub fn thread_writers(&self) -> usize {
        self.thread_counts() - self.unknown_host_calls.thread.inert
    }

    /// The last count was `call`, with operands of `tier`. When a mod thread made it, note whether
    /// it could change an object of a mod's: not when it runs no code of one (`io_epoch.rs` argues
    /// that for each member it lists) and its operands are text, numbers and the JDK's plain data.
    pub fn note_thread_inert(&mut self, call: &crate::runtime::MethodRef, tier: crate::runtime::OperandTier) {
        if self.unknown_host_calls.on_thread
            && tier != crate::runtime::OperandTier::Other
            && !crate::runtime::io_epoch::counted_call_sets_epoch(call, tier)
        {
            self.unknown_host_calls.thread.inert += 1;
        }
    }

    /// The call a mod thread counted last.
    pub fn last_thread_count(&self) -> &str {
        &self.unknown_host_calls.thread.last
    }

    /// [`Self::counted_call_gave_a_number`] for the calls of the dispatch thread alone.
    pub fn dispatch_call_gave_a_number(&self) -> bool {
        let counts = &self.unknown_host_calls;
        self.counted_value_answered
            || counts.iter().any(|(key, count)| {
                let count = count - counts.thread.calls.get(key).copied().unwrap_or(0);
                count > 0
                    && gave_a_number(key)
                    && !(key == RANDOM && count <= self.compared_on_dispatch())
            })
    }
}

/// The one call [`StdHost::note_compared_number`] is about.
const RANDOM: &str = "java/lang/Math#random()D";

/// [`StdHost::counted_call_gave_a_number`] for one `owner#name` + descriptor key.
fn gave_a_number(key: &str) -> bool {
    let Some((owner, member)) = key.split_once('#') else {
        return false;
    };
    let result = match member.rsplit_once(')') {
        Some((_, result)) => result,
        // A field's descriptor follows its name with nothing between: `xD`, `sizes[I`, `CODECL..;`.
        None if owner == VEC3 && matches!(member, "xD" | "yD" | "zD") => return false,
        None => match member.len().checked_sub(1).map(|at| member.split_at(at)) {
            Some((name, _)) if name.ends_with('[') => return false,
            Some((_, last)) => last,
            None => return false,
        },
    };
    match result {
        "D" | "F" | "S" | "B" | "C" => true,
        "I" | "J" => !owner.starts_with("java/io/") && !owner.starts_with("java/nio/"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Host;

    #[test]
    fn a_counted_number_is_told_from_everything_else() {
        for key in [
            "net/minecraft/world/phys/Vec3#length()D",
            "net/minecraft/world/phys/Vec3#x()D",
            "net/minecraft/util/Mth#cos(F)F",
            "net/minecraft/core/BlockPos#getX()I",
            "java/util/Random#nextLong()J",
            "demo/Host#small(Ljava/lang/String;)S",
            "demo/Host#sizeI",
        ] {
            assert!(gave_a_number(key), "{key}");
        }
        for key in [
            "net/minecraft/world/phys/Vec3#<init>(DDD)V",
            "net/minecraft/world/phys/Vec3#xD",
            "net/minecraft/world/phys/Vec3#add(DDD)Lnet/minecraft/world/phys/Vec3;",
            "net/minecraft/SharedConstants#IS_RUNNING_IN_IDEZ",
            "demo/Host#sizes[I",
            "demo/Host#sizes()[I",
            "demo/Host#CODECLcom/mojang/serialization/Codec;",
            "java/io/InputStream#read([B)I",
            "java/nio/channels/FileChannel#size()J",
            "org/joml/Vector3f#<load>()V",
            "decaf/GameMixins#<late selection>()V",
            "no member",
            "demo/Host#",
        ] {
            assert!(!gave_a_number(key), "{key}");
        }
    }

    #[test]
    fn a_number_that_is_only_compared_is_not_one_the_mod_computes_with() {
        let mut host = StdHost::default();
        let random = crate::runtime::MethodRef {
            owner: "java/lang/Math".into(),
            name: "random".into(),
            descriptor: "()D".into(),
        };
        host.note_compared_number();
        host.unknown_operand_call(&random).unwrap();
        assert!(!host.counted_call_gave_a_number());
        let mark = host.unknown_calls_mark();
        // One that is not proved, then a proved one: a rewind takes both back.
        host.unknown_operand_call(&random).unwrap();
        host.note_compared_number();
        host.unknown_operand_call(&random).unwrap();
        assert!(host.counted_call_gave_a_number());
        host.rewind_unknown_calls(mark);
        assert!(!host.counted_call_gave_a_number());
        assert_eq!(host.compared_numbers(), 1);
        host.unknown_operand_call(&random).unwrap();
        assert!(host.counted_call_gave_a_number());
    }

    #[test]
    fn a_counted_file_name_can_supply_numbers_even_after_only_comparisons() {
        let mut host = StdHost::default();
        host.note_compared_number();
        host.unknown_operand_call(&crate::runtime::MethodRef {
            owner: "java/lang/Math".into(),
            name: "random".into(),
            descriptor: "()D".into(),
        })
        .unwrap();
        assert!(!host.counted_call_gave_a_number());
        assert!(!host.dispatch_call_gave_a_number());
        host.note_counted_value();
        assert!(host.counted_call_gave_a_number());
        assert!(host.dispatch_call_gave_a_number());
    }

    #[test]
    fn cicadas_digest_is_the_one_in_the_docs() {
        let hex: String = CICADA_SHA256.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ca9533dc260b7ca54fc1043cabb7acfb59f3d8e1414916306c17e84b8e7effb5"
        );
    }

    #[test]
    fn what_a_mod_thread_counts_is_told_apart() {
        let mut host = StdHost::default();
        let random = crate::runtime::MethodRef {
            owner: "java/lang/Math".into(),
            name: "random".into(),
            descriptor: "()D".into(),
        };
        host.count_for_mod_thread(true);
        host.note_compared_number();
        let _ = host.unknown_operand_call(&random);
        assert_eq!((host.thread_counts(), host.thread_writers()), (0, 0));
        assert!(!host.counted_call_gave_a_number());
        let _ = host.unknown_operand_call(&random);
        assert_eq!((host.thread_counts(), host.thread_writers()), (1, 1));
        // A string can name a class of the mod's, and an object can be its own.
        let bundle = crate::runtime::MethodRef {
            owner: "java/util/ResourceBundle".into(),
            name: "getBundle".into(),
            descriptor: "(Ljava/lang/String;)Ljava/util/ResourceBundle;".into(),
        };
        host.note_thread_inert(&bundle, crate::runtime::OperandTier::Pure);
        host.note_thread_inert(&random, crate::runtime::OperandTier::Other);
        assert_eq!((host.thread_counts(), host.thread_writers()), (1, 1));
        host.note_thread_inert(&random, crate::runtime::OperandTier::Pure);
        assert_eq!((host.thread_counts(), host.thread_writers()), (1, 0));
        assert_eq!(host.last_thread_count(), RANDOM);
        // The number closes the known values, and only the thread is to blame.
        assert!(host.counted_call_gave_a_number() && !host.dispatch_call_gave_a_number());
        host.count_for_mod_thread(false);
        host.note_thread_inert(&random, crate::runtime::OperandTier::Pure);
        host.note_compared_number();
        let _ = host.unknown_operand_call(&random);
        assert!(!host.dispatch_call_gave_a_number());
        let _ = host.unknown_operand_call(&random);
        assert!(host.dispatch_call_gave_a_number());
        assert_eq!((host.thread_counts(), host.thread_writers()), (1, 0));
    }
}
