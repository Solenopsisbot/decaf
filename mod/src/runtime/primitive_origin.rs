//! Which numeric arguments of a call site are known not to come from a counted call (review17
//! F1/F2 rule (a)).
//!
//! A counted host call that returns a primitive answers the host's neutral `0`
//! (`StdHost::neutral_unmodelled_result`), and a primitive carries no mark of where it came from.
//! `durability(ArmorType.HELMET.getDurability(n))` used to record a known maximum damage of 0
//! when `getDurability` was counted (Advanced Netherite's armour). So once a counted call has
//! answered a number in a session (`StdHost::counted_numeric_answered`), a builder setter's
//! numeric argument is written as unknown unless the calling frame proves where it came from.
//!
//! This pass reads the calling method's bytecode once (cached like `reference_identity`'s, whose
//! instruction decoding it shares) and tracks, for every operand-stack word and local, the call
//! sites (`invokevirtual`/`special`/`static`/`interface` pcs) whose results it may be made of,
//! or that it is not proven at all. Constants (`iconst`, `bipush`, `sipush`, a numeric or string
//! `ldc`) are made of no call; arithmetic, a conversion or a comparison is made of what its
//! operands are; locals, `dup`s and `swap` carry their words; a merge takes the union. A method
//! parameter, a field, an array element, an `invokedynamic` result and a merge with any of them
//! is not proven. The runtime then accepts an argument when none of its call sites has been
//! counted in this frame (`StdHost::note_counted_site`): `stacksTo(16)`,
//! `durability(ArmorType.HELMET.getDurability(15))` with `getDurability` modelled, but not
//! `durability(Unmodelled.number() * 2 + 5)`.
//!
//! A call's result is made of its own site, of its numeric arguments, and of whatever proven words
//! its receiver and reference arguments are made of. So a modelled call given a placeholder
//! (`getDurability(placeholder)`) passes it on, and so does a box of one
//! (`Integer.valueOf(n).intValue()`, `Integer.parseInt(String.valueOf(n))`). A reference argument
//! at the setter is proven the same way (round 19, review18 M1: `component(MAX_DAMAGE, n)` boxes
//! `n` through `Integer.valueOf`).
//!
//! A call that runs a jar body answers what that body returns, which this frame cannot see (a
//! getter of a field a counted call filled, a lambda's captured value). So when a jar body
//! returns a number (or a box of one) after the session's first counted number, the same pass
//! proves its return word in the callee's frame ([`clean_return`]): constants, its own
//! uncounted call sites, and (only when the frame was entered straight from a call site with the
//! same name and descriptor, so its parameters are that site's arguments) its numeric
//! parameters. A return it cannot prove marks the caller's call site as unproven in the caller's
//! frame (round 19, review18 M2).
//!
//! Round 20 (review19): a host call given a receiver or reference argument the frame cannot prove
//! (a field, a reference parameter, a `new` object, a lambda, an array) answers something
//! unproven ([`clean_inputs`]); the only proven reference static is a game `static final` the host
//! models exactly ([`STATIC`]); a jar method's returned reference is proven as a number is; an
//! unproven return survives the other jar frames one call instruction runs; a jar member answered
//! without a return instruction (`@Accessor`, a static shadow body, a host-answered jar call) is
//! unproven; a `@ModifyVariable` replacement voids its frame ([`FrameProof::void`]).
//!
//! r20fix (review20): a callback's answer (a lambda or method reference run behind a functional
//! interface, `Integer::intValue` included) is never proven, nor is a reflective call's
//! ([`reflective_call`]: `Field#getInt`, `Array.get`, `Array.newInstance`), and a jar method's or
//! `@Accessor`'s `boolean` return is proven like a number's.
//!
//! Limitations (the interpreter is frozen since round 20: HotSpot is the main line, and these are
//! not going to be closed here). A number put into a host object through a call whose receiver is
//! proven (`builder.add(n)`, `list.add(n)` on a list a proven call made) and read back out of it
//! reads as that call's result. Control flow is not followed into the proof: a constant chosen by
//! a branch on a counted value (an implicit flow) still reads as a constant. A numeric parameter at
//! a setter in its own frame is never proven (exact values are lost there, not leaked). The
//! `@ModifyArg` half of the direct-entry rule (`PendingJarInvoke::args_modified`) is observable:
//! a handler that returns a constant (`constArg(int d) { return 42; }`) proves its own return, so
//! only that rule keeps the callee's parameter unproven (review20 F13, the `d1_n5_const` row of
//! `builder_models_jar_tests.rs`). `jsr`/`ret`, a method too large for the budget or a class it
//! cannot decode proves nothing.

use super::*;
use std::{cell::Cell, collections::BTreeMap, rc::Rc};

/// Work the pass may do for one method, in slot operations, as `reference_identity`'s.
const MAX_WORK: usize = 4_000_000;
const MAX_CACHED_METHODS: usize = 8192;
const MAX_CACHED_CODE_BYTES: usize = 16 << 20;
/// Call sites one word may be made of before it is simply not proven.
const MAX_SOURCES: usize = 8;
/// A source at or above this is not a call site but numeric parameter `source - PARAMETER`
/// (its first local): proven only where the caller's argument is (a direct call's return), never
/// at a setter in this frame.
const PARAMETER: u32 = 1 << 20;
/// A source at or above this is not a call site but a static field read, its constant-pool
/// index `source - STATIC`: a game `static final` the host models exactly (`ArmorType.BOOTS`) is
/// proven, any other static is not (round 20, review19 N1). The runtime decides which
/// ([`static_field`], `Runtime::source_unproven`).
const STATIC: u32 = 1 << 21;
/// The index of an invoke's entry that stands for its receiver and reference arguments together
/// ([`clean_inputs`]): present only when every one of them is proven, with their sources.
const INPUTS: usize = usize::MAX;

/// One word: `None` when it is not proven, else the call-site pcs it may be made of (sorted;
/// empty for a constant).
type Word = Option<Vec<u32>>;
/// Per invoke pc: for each argument (descriptor order, receiver excluded) that is proven, its
/// index and the call sites it may be made of. Per value-return pc: index 0 with the returned
/// word's sources, when it is proven.
/// Per invoke pc also an [`INPUTS`] entry when its receiver and every reference argument are proven.
pub(crate) type Proofs = BTreeMap<u32, Vec<(usize, Vec<u32>)>>;
type Cache = BTreeMap<String, (Rc<[u8]>, Option<Rc<Proofs>>)>;

thread_local! {
    static PROOFS: RefCell<(Cache, usize)> = const { RefCell::new((BTreeMap::new(), 0)) };
    /// A jar body's value return was not proven ([`clean_return`]) since the caller's invoke
    /// instruction last cleared it: that call site's results are not proven either.
    static RETURN_UNPROVEN: Cell<bool> = const { Cell::new(false) };
    /// The (runtime, frame id) whose value return [`note_returned`] saw last: a frame that
    /// answers without one ran no return instruction the proof could check.
    static LAST_RETURN: Cell<(usize, u64)> = const { Cell::new((0, u64::MAX)) };
    /// The next frame `Runtime::invoke` starts is entered straight from a call site with its own
    /// name and descriptor and unmodified arguments: its parameters are that site's arguments.
    static DIRECT_NEXT: Cell<bool> = const { Cell::new(false) };
    /// Frames entered that way, as (runtime, frame id), innermost last.
    static DIRECT_FRAMES: RefCell<Vec<(usize, u64)>> = const { RefCell::new(Vec::new()) };
}

/// Note that a jar body's value return was not proven.
pub(crate) fn note_return_unproven() {
    RETURN_UNPROVEN.with(|flag| flag.set(true));
}

/// Whether a jar body's value return was not proven since the last call, clearing it.
pub(crate) fn take_return_unproven() -> bool {
    RETURN_UNPROVEN.with(|flag| flag.replace(false))
}

/// Note that `frame_id` of `runtime` reached a value return instruction.
pub(crate) fn note_returned(runtime: usize, frame_id: u64) {
    LAST_RETURN.with(|last| last.set((runtime, frame_id)));
}

/// Whether the last value return [`note_returned`] saw was `frame_id`'s of `runtime`: a frame
/// that has just answered did so through its own return instruction (no frame runs after it).
pub(crate) fn returned(runtime: usize, frame_id: u64) -> bool {
    LAST_RETURN.with(|last| last.get() == (runtime, frame_id))
}

/// The constant-pool index of the static field a source stands for, when it is one.
pub(crate) fn static_field(source: u32) -> Option<u16> {
    source
        .checked_sub(STATIC)
        .and_then(|index| u16::try_from(index).ok())
}

/// Whether the call instruction at `at` (`invoke*`) is reflective: a method of
/// `java.lang.reflect` (`Field#getInt`, `Array.get`, `Array.newInstance`, `Method#invoke`) or of
/// `java.lang.invoke` (`MethodHandle#invoke`, `VarHandle#get`). Its answer is what a field, an
/// array or another method holds, which its constant arguments (`M.class`, `"DUR"`, `null`) only
/// name, so it is never proven (r20fix, review20 F11). An unreadable instruction counts as one.
pub(crate) fn reflective_call(file: &ClassFile, code: &[u8], at: usize) -> bool {
    let (Some(&high), Some(&low)) = (code.get(at + 1), code.get(at + 2)) else {
        return true;
    };
    file.method_site(u16::from_be_bytes([high, low]))
        .map_or(true, |site| {
            site.method.owner.starts_with("java/lang/reflect/")
                || site.method.owner.starts_with("java/lang/invoke/")
        })
}

/// One frame's proof state in the run loop: the method's proofs, read once
/// ([`FrameProof::proofs`]), and the call sites of this frame whose results are not proven though
/// nothing counted (a host call given an unproven receiver or reference argument, [`clean_inputs`]).
/// Kept in the frame rather than in the host's counted sites, so a frame with many such calls
/// never fills that table, and they end with the frame.
pub(crate) struct FrameProof {
    proofs: Option<Option<Rc<Proofs>>>,
    unproven: Vec<u32>,
    /// A `@ModifyVariable` handler replaced one of this frame's locals (round 20, review19 N4): the
    /// proofs read the bytecode's own word for it, so nothing in the frame is proven from then on.
    /// Only this frame: a frame it calls gets the replaced value as an argument, which only a
    /// direct return accepts, and the caller's word for that result is this (void) frame's.
    voided: bool,
}

impl FrameProof {
    /// A frame's state as it starts.
    pub(crate) fn new() -> Self {
        Self {
            proofs: None,
            unproven: Vec::new(),
            voided: false,
        }
    }

    /// Whether a `@ModifyVariable` handler replaced one of this frame's locals: nothing in it is
    /// proven then.
    pub(crate) fn void(&self) -> bool {
        self.voided
    }

    /// A `@ModifyVariable` handler replaced one of this frame's locals ([`Self::void`]).
    pub(crate) fn note_variable_modified(&mut self) {
        self.voided = true;
    }

    /// The frame's proofs, analysed (or taken from the cache) the first time they are asked for.
    pub(crate) fn proofs(
        &mut self,
        file: &ClassFile,
        method: &str,
        desc: &str,
        is_static: bool,
        code: &[u8],
    ) -> Option<Rc<Proofs>> {
        self.proofs
            .get_or_insert_with(|| method_proofs(file, method, desc, is_static, code))
            .clone()
    }

    /// The call at `pc` answered something that is not proven.
    pub(crate) fn note_unproven(&mut self, pc: u32) {
        if !self.unproven.contains(&pc) {
            self.unproven.push(pc);
        }
    }

    /// Whether the call at `pc` answered something not proven ([`Self::note_unproven`]).
    pub(crate) fn is_unproven(&self, pc: u32) -> bool {
        self.unproven.contains(&pc)
    }
}

/// Set whether the next frame started is entered directly ([`DIRECT_NEXT`]).
pub(crate) fn set_direct_next(direct: bool) {
    DIRECT_NEXT.with(|flag| flag.set(direct));
}

/// Whether the frame being started is entered directly, clearing it.
pub(crate) fn take_direct_next() -> bool {
    DIRECT_NEXT.with(|flag| flag.replace(false))
}

/// A frame entered directly starts.
pub(crate) fn enter_direct(runtime: usize, frame_id: u64) {
    DIRECT_FRAMES.with(|frames| frames.borrow_mut().push((runtime, frame_id)));
}

/// The innermost frame entered directly ends.
pub(crate) fn leave_direct() {
    DIRECT_FRAMES.with(|frames| frames.borrow_mut().pop());
}

/// Whether `frame_id` of `runtime` was entered directly (it is then the innermost such frame).
pub(crate) fn is_direct(runtime: usize, frame_id: u64) -> bool {
    DIRECT_FRAMES.with(|frames| frames.borrow().last() == Some(&(runtime, frame_id)))
}

/// The arguments of the call at `at` in `method` proven not to come from a counted call (bit
/// `i` for argument `i`): each is made only of constants and of results of call sites in this
/// frame for which `counted(pc)` is false. `0` when nothing is proven. A parameter of this frame
/// is not proven here: a caller may pass a counted value.
///
/// `counted(source)` answers for a call site of this frame and for a static field read
/// ([`static_field`]); a parameter is decided here.
pub(crate) fn clean_arguments(proofs: &Proofs, at: usize, counted: impl Fn(u32) -> bool) -> u64 {
    let Some(arguments) = proofs.get(&(at as u32)) else {
        return 0;
    };
    arguments
        .iter()
        .filter(|(index, sources)| {
            *index < 64
                && sources
                    .iter()
                    .all(|source| clean_source(*source, false, &counted))
        })
        .fold(0, |mask, (index, _)| mask | 1 << index)
}

/// Whether one source of a word is proven not to come from a counted call: a parameter only when
/// `parameters` (a direct frame's return), anything else as `counted` answers.
fn clean_source(source: u32, parameters: bool, counted: impl Fn(u32) -> bool) -> bool {
    if (PARAMETER..STATIC).contains(&source) {
        parameters
    } else {
        !counted(source)
    }
}

/// Whether the call at `at` was given only proven inputs: its receiver (when it has one) and every
/// reference argument are made of constants, of this frame's uncounted call sites and of the
/// statics `counted` accepts (round 20, review19 N1). A host call answering from an unproven
/// reference (`BOXED.intValue()` of a static `Integer` field, `unbox(Integer b) { return b; }`,
/// `ATOMIC.get()`) answers something the proof cannot see either.
pub(crate) fn clean_inputs(proofs: &Proofs, at: usize, counted: impl Fn(u32) -> bool) -> bool {
    proofs.get(&(at as u32)).is_some_and(|words| {
        words.iter().any(|(index, sources)| {
            *index == INPUTS
                && sources
                    .iter()
                    .all(|source| clean_source(*source, false, &counted))
        })
    })
}

/// Whether the value the return instruction at `at` in `method` hands back is proven not to come
/// from a counted call: made only of constants, of results of this frame's call sites for which
/// `counted(pc)` is false, and, when `direct` (the frame was entered straight from a call site
/// whose arguments are its parameters, so the caller's word for the result already holds them),
/// of its numeric parameters.
pub(crate) fn clean_return(
    proofs: &Proofs,
    at: usize,
    direct: bool,
    counted: impl Fn(u32) -> bool,
) -> bool {
    proofs.get(&(at as u32)).is_some_and(|words| {
        words.iter().any(|(index, sources)| {
            *index == 0
                && sources
                    .iter()
                    .all(|source| clean_source(*source, direct, &counted))
        })
    })
}

/// `method`'s proofs, from the cache or analysed; `None` when it cannot be analysed.
fn method_proofs(
    file: &ClassFile,
    method: &str,
    desc: &str,
    is_static: bool,
    code: &[u8],
) -> Option<Rc<Proofs>> {
    let key = format!("{}.{method}{desc}", file.name);
    let cached = PROOFS.with(|cache| {
        cache
            .borrow()
            .0
            .get(&key)
            .filter(|(bytes, _)| **bytes == *code)
            .map(|(_, proofs)| proofs.clone())
    });
    match cached {
        Some(proofs) => proofs,
        None => {
            let proofs = analyse(file, desc, is_static, method, code).map(Rc::new);
            PROOFS.with(|cache| {
                let (table, bytes) = &mut *cache.borrow_mut();
                if table.len() >= MAX_CACHED_METHODS || *bytes + code.len() > MAX_CACHED_CODE_BYTES
                {
                    table.clear();
                    *bytes = 0;
                }
                *bytes += code.len();
                table.insert(key, (Rc::from(code), proofs.clone()));
            });
            proofs
        }
    }
}

/// The words a merge or an operation over `words` is made of: the union of their call sites,
/// or not proven when any is not (or the union is too large).
fn join<'a>(words: impl IntoIterator<Item = &'a Word>) -> Word {
    let mut sources = Vec::new();
    for word in words {
        sources.extend_from_slice(word.as_deref()?);
    }
    sources.sort_unstable();
    sources.dedup();
    (sources.len() <= MAX_SOURCES).then_some(sources)
}

/// One method's abstract frame, in words.
#[derive(Clone, PartialEq, Eq)]
struct State {
    locals: Vec<Word>,
    stack: Vec<Word>,
}

impl State {
    /// Merge in place; whether anything changed, `None` for stack heights a verified class
    /// never has.
    fn merge(&mut self, other: &State) -> Option<bool> {
        if self.stack.len() != other.stack.len() {
            return None;
        }
        let mut changed = false;
        if self.locals.len() < other.locals.len() {
            self.locals.resize(other.locals.len(), None);
            changed = true;
        }
        for (index, slot) in self.locals.iter_mut().enumerate() {
            let merged = join([&*slot, other.locals.get(index).unwrap_or(&None)]);
            changed |= merged != *slot;
            *slot = merged;
        }
        for (slot, other) in self.stack.iter_mut().zip(&other.stack) {
            let merged = join([&*slot, other]);
            changed |= merged != *slot;
            *slot = merged;
        }
        Some(changed)
    }
}

fn analyse(
    file: &ClassFile,
    desc: &str,
    is_static: bool,
    method: &str,
    code: &[u8],
) -> Option<Proofs> {
    let handlers = file.exception_handlers(method, desc).ok()?;
    let mut starts = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        starts.push(pc);
        pc += reference_identity::instruction_length(code, pc)?;
    }
    let mut leader = vec![false; code.len() + 1];
    leader[0] = true;
    for handler in &handlers {
        *leader.get_mut(handler.handler_pc as usize)? = true;
    }
    for &pc in &starts {
        let targets = reference_identity::successors(code, pc)?;
        let next = pc + reference_identity::instruction_length(code, pc)?;
        if targets != [next] {
            for target in targets {
                *leader.get_mut(target)? = true;
            }
            leader[next] = true;
        }
    }
    let blocks: Vec<usize> = starts.iter().copied().filter(|pc| leader[*pc]).collect();
    let mut block_of = vec![0usize; code.len()];
    let mut current = 0;
    for &pc in &starts {
        if leader[pc] {
            current = blocks.binary_search(&pc).ok()?;
        }
        block_of[pc] = current;
    }
    let ends: Vec<usize> = (0..blocks.len())
        .map(|b| blocks.get(b + 1).copied().unwrap_or(code.len()))
        .collect();
    // `this` and reference parameters are not proven; a numeric parameter is made of the
    // caller's argument (`PARAMETER + its first local`), which only a direct call's return may
    // rely on ([`clean_return`]).
    let mut parameters: Vec<Word> = vec![None; usize::from(!is_static)];
    for argument in descriptor_arguments(desc) {
        let word =
            is_numeric_descriptor(&argument).then(|| vec![PARAMETER + parameters.len() as u32]);
        parameters.extend(std::iter::repeat_n(
            word,
            reference_identity::words(&argument),
        ));
    }
    let mut entry: Vec<Option<State>> = vec![None; blocks.len()];
    entry[0] = Some(State {
        locals: parameters,
        stack: Vec::new(),
    });
    let mut queued = vec![false; blocks.len()];
    let mut work = vec![0usize];
    queued[0] = true;
    let mut proofs = Proofs::new();
    let mut done = 0usize;
    let mut charge = |amount: usize| {
        done += amount;
        (done <= MAX_WORK).then_some(())
    };
    let merge = |entry: &mut Vec<Option<State>>,
                 work: &mut Vec<usize>,
                 queued: &mut Vec<bool>,
                 target: usize,
                 state: &State|
     -> Option<()> {
        let changed = match &mut entry[target] {
            Some(existing) => existing.merge(state)?,
            slot @ None => {
                *slot = Some(state.clone());
                true
            }
        };
        if changed && !queued[target] {
            queued[target] = true;
            work.push(target);
        }
        Some(())
    };
    while let Some(block) = work.pop() {
        queued[block] = false;
        let mut state = entry[block].clone()?;
        charge(state.locals.len() + state.stack.len())?;
        let mut pc = blocks[block];
        loop {
            charge(1)?;
            for handler in &handlers {
                if (handler.start_pc as usize..handler.end_pc as usize).contains(&pc) {
                    let target = block_of[handler.handler_pc as usize];
                    charge(state.locals.len() + 1)?;
                    let at_handler = State {
                        locals: state.locals.clone(),
                        stack: vec![None],
                    };
                    merge(&mut entry, &mut work, &mut queued, target, &at_handler)?;
                }
            }
            if matches!(code[pc], 0xb6..=0xb9) {
                let index = u16::from_be_bytes([*code.get(pc + 1)?, *code.get(pc + 2)?]);
                let descriptor = file.method_ref(index).ok()?.descriptor;
                let arguments = descriptor_arguments(&descriptor);
                let total: usize = arguments.iter().map(|a| reference_identity::words(a)).sum();
                let mut offset = state.stack.len().checked_sub(total)?;
                let mut proven = Vec::new();
                // The receiver and the reference arguments, for [`clean_inputs`].
                let mut inputs = Vec::new();
                if code[pc] != 0xb8 {
                    inputs.push(state.stack.get(offset.checked_sub(1)?)?.clone());
                }
                for (position, argument) in arguments.iter().enumerate() {
                    let width = reference_identity::words(argument);
                    let words = state.stack.get(offset..offset + width)?;
                    if let Some(sources) = join(words) {
                        proven.push((position, sources));
                    }
                    if !is_numeric_descriptor(argument) {
                        inputs.extend_from_slice(words);
                    }
                    offset += width;
                }
                if let Some(sources) = join(&inputs) {
                    proven.push((INPUTS, sources));
                }
                // A block reprocessed later starts from a merged (never more proven) state, so
                // the last visit holds the fixpoint's proof.
                proofs.insert(pc as u32, proven);
            }
            // A value return: the word(s) it hands back.
            if matches!(code[pc], 0xac..=0xb0) {
                let width = if matches!(code[pc], 0xad | 0xaf) {
                    2
                } else {
                    1
                };
                let at = state.stack.len().checked_sub(width)?;
                let proven = join(&state.stack[at..])
                    .map(|sources| vec![(0, sources)])
                    .unwrap_or_default();
                proofs.insert(pc as u32, proven);
            }
            step(file, code, pc, &mut state)?;
            let targets = reference_identity::successors(code, pc)?;
            let next = pc + reference_identity::instruction_length(code, pc)?;
            if next < ends[block] && targets == [next] {
                pc = next;
                continue;
            }
            for target in targets {
                let target = block_of[target];
                charge(state.locals.len() + state.stack.len())?;
                merge(&mut entry, &mut work, &mut queued, target, &state)?;
            }
            break;
        }
    }
    Some(proofs)
}

/// Apply the instruction at `pc` to `state`, in words. `None` for `jsr`/`ret` and anything the
/// pass does not decode.
fn step(file: &ClassFile, code: &[u8], pc: usize, state: &mut State) -> Option<()> {
    let op = *code.get(pc)?;
    let u1 = |at: usize| code.get(pc + at).copied();
    let u2 = |at: usize| Some(u16::from_be_bytes([u1(at)?, u1(at + 1)?]));
    let constant = || Some(Vec::new());
    let pop = |stack: &mut Vec<Word>, n: usize| -> Option<Vec<Word>> {
        let at = stack.len().checked_sub(n)?;
        Some(stack.split_off(at))
    };
    match op {
        // Loads and stores: `kind` 0..=4 for i, l, f, d, a.
        0x15..=0x19 => load(state, op - 0x15, usize::from(u1(1)?)),
        0x1a..=0x2d => load(state, (op - 0x1a) / 4, usize::from((op - 0x1a) % 4)),
        0x36..=0x3a => store(state, op - 0x36, usize::from(u1(1)?))?,
        0x3b..=0x4e => store(state, (op - 0x3b) / 4, usize::from((op - 0x3b) % 4))?,
        0xc4 => match u1(1)? {
            inner @ 0x15..=0x19 => load(state, inner - 0x15, usize::from(u2(2)?)),
            inner @ 0x36..=0x3a => store(state, inner - 0x36, usize::from(u2(2)?))?,
            // `wide iinc` adds a constant: the local stays what it was made of.
            0x84 => {}
            _ => return None,
        },
        // `iinc` adds a constant.
        0x84 => {}
        // Constants.
        0x01..=0x11 => {
            let (_, pushed) = reference_identity::fixed_effect(op)?;
            state.stack.extend(std::iter::repeat_n(constant(), pushed));
        }
        // `ldc`: a `CONSTANT_Dynamic` runs a bootstrap method, so only plain constants count.
        0x12..=0x14 => {
            let index = if op == 0x12 {
                u16::from(u1(1)?)
            } else {
                u2(1)?
            };
            let word = matches!(
                file.pool.get(index as usize),
                Some(
                    Cp::Integer(_)
                        | Cp::Float(_)
                        | Cp::Long(_)
                        | Cp::Double(_)
                        | Cp::String(_)
                        | Cp::Class(_)
                )
            )
            .then(Vec::new);
            let width = if op == 0x14 { 2 } else { 1 };
            state.stack.extend(std::iter::repeat_n(word, width));
        }
        // dup, dup_x1, dup_x2, dup2, dup2_x1, dup2_x2.
        0x59..=0x5e => {
            let (n, m) = [(1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)][usize::from(op - 0x59)];
            let len = state.stack.len();
            let at = len.checked_sub(n + m)?;
            let top = state.stack[len - n..].to_vec();
            state.stack.splice(at..at, top);
        }
        0x5f => {
            let len = state.stack.len();
            state.stack.swap(len.checked_sub(1)?, len.checked_sub(2)?);
        }
        // Arithmetic, shifts, bitwise, conversions and comparisons: made of their operands.
        0x60..=0x83 | 0x85..=0x98 => {
            let (popped, pushed) = reference_identity::fixed_effect(op)?;
            let operands = pop(&mut state.stack, popped)?;
            let word = join(&operands);
            state.stack.extend(std::iter::repeat_n(word, pushed));
        }
        // Field reads and writes: a field is never proven, except that a static reference is the
        // static it was read from ([`STATIC`]), which the runtime accepts when a game class holds
        // it (an enum constant such as `ArmorType.BOOTS`, a vanilla `ToolMaterial`).
        0xb2..=0xb5 => {
            let index = u2(1)?;
            let field = file.field_ref(index).ok()?;
            let size = reference_identity::words(&field.descriptor);
            pop(
                &mut state.stack,
                [0, size, 1, 1 + size][usize::from(op - 0xb2)],
            )?;
            if op == 0xb2 && field.descriptor.starts_with(['L', '[']) {
                state.stack.push(Some(vec![STATIC + u32::from(index)]));
            } else if matches!(op, 0xb2 | 0xb4) {
                state.stack.extend(std::iter::repeat_n(None, size));
            }
        }
        // Calls: a result is made of its own call site and of its numeric arguments (a modelled
        // `getDurability(n)` given a placeholder answers from it), and of whatever a proven
        // receiver or reference argument is made of (`Integer.valueOf(n).intValue()`). One that
        // is not proven (a field, a parameter) adds nothing to the word: a jar body's answer is
        // proven in its own frame, and a host call given one is a site the run loop marks
        // ([`clean_inputs`], [`FrameProof::note_unproven`]). An `invokedynamic` result is not
        // proven.
        0xb6..=0xba => {
            let descriptor = if op == 0xba {
                file.invoke_dynamic_descriptor(u2(1)?).ok()?
            } else {
                file.method_ref(u2(1)?).ok()?.descriptor
            };
            let arguments = descriptor_arguments(&descriptor);
            let total: usize = arguments.iter().map(|a| reference_identity::words(a)).sum();
            let popped = pop(&mut state.stack, total)?;
            let mut sources = vec![Some(vec![pc as u32])];
            if matches!(op, 0xb6 | 0xb7 | 0xb9) {
                let receiver = pop(&mut state.stack, 1)?;
                sources.extend(receiver.into_iter().filter(Option::is_some));
            }
            let mut offset = 0;
            for argument in &arguments {
                let width = reference_identity::words(argument);
                let words = popped.get(offset..offset + width)?;
                if is_numeric_descriptor(argument) {
                    sources.extend_from_slice(words);
                } else {
                    sources.extend(words.iter().filter(|word| word.is_some()).cloned());
                }
                offset += width;
            }
            let word = if op == 0xba { None } else { join(&sources) };
            let result = reference_identity::words(return_desc(&descriptor));
            state.stack.extend(std::iter::repeat_n(word, result));
        }
        // `checkcast` keeps its operand.
        0xc0 => {}
        0xc5 => {
            pop(&mut state.stack, usize::from(u1(3)?))?;
            state.stack.push(None);
        }
        // Everything else (`new`, array loads and stores, `instanceof`, branches, returns,
        // `athrow`, `pop`s, monitors): pushes nothing proven.
        _ => {
            let (popped, pushed) = match op {
                0xbb => (0, 1),
                _ => reference_identity::fixed_effect(op)?,
            };
            pop(&mut state.stack, popped)?;
            state.stack.extend(std::iter::repeat_n(None, pushed));
        }
    }
    Some(())
}

/// `xload index`, `kind` 0..=4 for i, l, f, d, a.
fn load(state: &mut State, kind: u8, index: usize) {
    let width = if matches!(kind, 1 | 3) { 2 } else { 1 };
    for at in index..index + width {
        let word = state.locals.get(at).cloned().flatten();
        state.stack.push(word);
    }
}

/// `xstore index`, `kind` 0..=4 for i, l, f, d, a.
fn store(state: &mut State, kind: u8, index: usize) -> Option<()> {
    let width = if matches!(kind, 1 | 3) { 2 } else { 1 };
    let at = state.stack.len().checked_sub(width)?;
    let words = state.stack.split_off(at);
    if state.locals.len() < index + width {
        state.locals.resize(index + width, None);
    }
    for (offset, word) in words.into_iter().enumerate() {
        state.locals[index + offset] = word;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Round 20 (review19 N5): only the frame its call site marks is entered directly (a jar call
    /// with its own name, descriptor and unreplaced arguments). The mark is taken once, so any
    /// other frame (a host callback, a Mixin handler, a class initialiser) is not, and its numeric
    /// parameters are never proven.
    #[test]
    fn only_the_marked_frame_is_entered_directly() {
        assert!(!take_direct_next());
        set_direct_next(true);
        assert!(take_direct_next());
        assert!(!take_direct_next());
        set_direct_next(false);
        assert!(!take_direct_next());
        enter_direct(1, 7);
        assert!(is_direct(1, 7));
        assert!(!is_direct(1, 8));
        assert!(!is_direct(2, 7));
        leave_direct();
        assert!(!is_direct(1, 7));
    }

    /// The proof on single instructions: a constant (`bipush 16`) and constant arithmetic are
    /// made of no call; a parameter and arithmetic over one are not proven; a call's result is
    /// made of its call site and keeps it through arithmetic and a local; a merge takes the
    /// union, and is not proven when either side is not.
    #[test]
    fn words_carry_the_call_sites_they_are_made_of() {
        let file =
            ClassFile::parse(&super::super::tests::weavable_class_bytes("demo/Proof")).unwrap();
        let mut state = State {
            locals: vec![None],
            stack: Vec::new(),
        };
        step(&file, &[0x10, 16], 0, &mut state).unwrap(); // bipush 16
        step(&file, &[0x05], 0, &mut state).unwrap(); // iconst_2
        step(&file, &[0x68], 0, &mut state).unwrap(); // imul
        assert_eq!(state.stack, [Some(vec![])]);
        step(&file, &[0x1a], 0, &mut state).unwrap(); // iload_0 (a parameter)
        assert_eq!(state.stack, [Some(vec![]), None]);
        step(&file, &[0x60], 0, &mut state).unwrap(); // iadd
        assert_eq!(state.stack, [None]);
        state.stack = vec![Some(vec![7]), Some(vec![])];
        step(&file, &[0x60], 0, &mut state).unwrap(); // iadd
        step(&file, &[0x3c], 0, &mut state).unwrap(); // istore_1
        step(&file, &[0x1b], 0, &mut state).unwrap(); // iload_1
        step(&file, &[0x86], 0, &mut state).unwrap(); // i2f
        assert_eq!(state.stack, [Some(vec![7])]);
        let mut left = State {
            locals: vec![Some(vec![3]), Some(vec![])],
            stack: vec![Some(vec![9])],
        };
        let right = State {
            locals: vec![Some(vec![1]), None],
            stack: vec![Some(vec![3])],
        };
        assert_eq!(left.merge(&right), Some(true));
        assert_eq!(left.locals, [Some(vec![1, 3]), None]);
        assert_eq!(left.stack, [Some(vec![3, 9])]);
        assert_eq!(left.merge(&right), Some(false));
        // Too many call sites: not proven.
        let many = (0..=MAX_SOURCES as u32)
            .map(|pc| Some(vec![pc]))
            .collect::<Vec<_>>();
        assert_eq!(join(&many), None);
        // `jsr` is not followed.
        assert!(step(&file, &[0xa8, 0, 3], 0, &mut state).is_none());
    }
}
