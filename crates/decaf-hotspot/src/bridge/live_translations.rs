//! `Component.translatable(key, args).getString()` on a server whose language decides the text.
//!
//! `TranslatableContents` keeps the caller's `Object[]` itself. The first use that prints it
//! (`decompose`) reads the template and the elements then, and keeps the parts for as long as the
//! language is the same object. So a store into the array before that use shows, and one after it
//! does not. The host's copy of the elements is from the factory call and decides neither.
//!
//! **Before the first read** the Java array is held here ([`Open`]) and read when `getString()`
//! asks. Every element has to be a `String` then: anything else would be printed with its own
//! `toString()`, or is a component that has parts of its own.
//!
//! **After it** the text is kept with the component's handle and the array is not looked at again.
//!
//! The game can print a component only once it was given one: by a call, or by mod code that
//! returns to it.
//!
//! * **Calls.** An array stays held only while the bridge sees no call but these two kinds: the
//!   factory, which stores its array, and a `getString()` answered here, which reads nothing but
//!   `String`s. Any other call, and anything counted or refused on any thread, may have been the
//!   first use. A copy shares the contents of its component, and making one is such a call.
//! * **Returns.** Each run of mod code the host starts is one [`mod_call`]. An array is held only
//!   when the factory was called straight from one, and is read only from that same one: not
//!   after it returned or threw, not from a callback inside it, and not from another thread. The
//!   end of any [`mod_call`] or task window, on any thread, ends every hold ([`RETURNS`]). Mod
//!   code that a native runs without a [`mod_call`], and a worker's, holds nothing.
//!
//! From then on the component's text is unknown, and `getString()` is counted as before.
//!
//! `translatableEscape` writes into the caller's array, and `translatableWithFallback` prints
//! another template: neither is held.
use super::*;

const COMPONENT: &str = "net/minecraft/network/chat/Component";
const MUTABLE: &str = "net/minecraft/network/chat/MutableComponent";
const OBJECTS: &str = "[Ljava/lang/Object;";

/// The arrays held at once. A caller that makes more components without reading one loses the first.
const MAX_OPEN: usize = 16;
// Work limits on this optional answer. Larger inputs follow the ordinary counted path.
const MAX_ARGUMENTS: i32 = 64;
const MAX_ARGUMENT_BYTES: usize = 64 * 1024;

/// The calls the `call` native handed to a [`Fast`] path, which enters no route. One of them may
/// run mod code or give a component to the game.
static FAST_CALLS: AtomicUsize = AtomicUsize::new(0);

pub(super) fn note_fast_call() {
    FAST_CALLS.fetch_add(1, Ordering::AcqRel);
}

/// Goes up when mod code starts and when it returns, on any thread. Its values also name the
/// [`mod_call`]s, from 1.
static RETURNS: AtomicU64 = AtomicU64::new(0);

/// Mod code returned to whatever ran it, which may print what it was given.
pub(super) fn note_return() {
    RETURNS.fetch_add(1, Ordering::AcqRel);
}

/// The [`mod_call`]s of this thread, 0 for none.
#[derive(Clone, Copy)]
struct Calls {
    /// The one whose Java code runs now. None inside a native: what a native calls back is not
    /// the code that called the native.
    running: u64,
    /// The one that called the native running now.
    caller: u64,
}

thread_local! {
    static CALLS: Cell<Calls> = const { Cell::new(Calls { running: 0, caller: 0 }) };
}

/// Puts back what [`CALLS`] was, also when the code inside unwinds.
struct Restore(Calls);

impl Drop for Restore {
    fn drop(&mut self) {
        CALLS.set(self.0);
    }
}

/// [`note_return`] when dropped.
struct Returned;

impl Drop for Returned {
    fn drop(&mut self) {
        note_return();
    }
}

/// Run `call`, which enters mod code once: an entrypoint, a listener, a task, a command. More than
/// one entry must not share a `mod_call`, since the host may use the first one's answer in between.
pub(crate) fn mod_call<R>(call: impl FnOnce() -> R) -> R {
    super::stack_window::entering_mod_code();
    let running = RETURNS.fetch_add(1, Ordering::AcqRel) + 1;
    let _restore = Restore(CALLS.replace(Calls { running, caller: 0 }));
    let _returned = Returned;
    call()
}

/// Run `body`, a native's, for the Java code that called it (`native::boundary`).
#[inline]
pub(crate) fn native_body<R>(body: impl FnOnce() -> R) -> R {
    let before = CALLS.get();
    CALLS.set(Calls {
        running: 0,
        caller: before.running,
    });
    let _restore = Restore(before);
    body()
}

pub(crate) fn running_mod_call() -> u64 {
    CALLS.get().running
}

/// Whether the [`mod_call`] `run` runs now, or called the native running now.
pub(super) fn called_by(run: u64) -> bool {
    let calls = CALLS.get();
    calls.running == run || calls.caller == run
}

/// What was skipped so far: a call that was counted or refused is one the game would have run.
/// With it, how often mod code returned.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Skipped {
    counted: usize,
    raised: usize,
    refused: usize,
    outside: usize,
    fast: usize,
    returns: u64,
}

/// A component whose text nothing has read yet, and the Java array it was made with.
struct Open {
    component: Value,
    array: GlobalRef,
    /// The [`mod_call`] that made it.
    maker: u64,
    skipped: Skipped,
}

#[derive(Default)]
pub(super) struct Translations {
    open: Vec<Open>,
    /// The proven template and first expansion of each component, by its handle.
    texts: HashMap<i64, (String, String)>,
    /// The template a test gives every component, in place of the launch's language.
    #[cfg(test)]
    template: Option<String>,
}

impl Translations {
    /// A call of `member` enters the bridge.
    pub(super) fn enter(&mut self, member: &MethodRef) {
        if !makes(member) && !reads(member) {
            self.close();
        }
    }

    /// Something may have read any component that is open.
    pub(super) fn close(&mut self) {
        self.open.clear();
    }

    /// The Java object of the component behind `id` is gone.
    pub(super) fn released(&mut self, id: i64) {
        self.texts.remove(&id);
    }
}

fn makes(member: &MethodRef) -> bool {
    member.owner == COMPONENT
        && member.name == "translatable"
        && member.descriptor
            == "(Ljava/lang/String;[Ljava/lang/Object;)Lnet/minecraft/network/chat/MutableComponent;"
}

fn reads(member: &MethodRef) -> bool {
    matches!(member.owner.as_str(), COMPONENT | MUTABLE)
        && member.name == "getString"
        && member.descriptor == "()Ljava/lang/String;"
}

impl State {
    fn skipped(&mut self) -> Skipped {
        let outside = {
            let ledger = self.ledger.lock().unwrap_or_else(|e| e.into_inner());
            ledger.outside_context_refusals
                + ledger.reentrant_refusals
                + ledger.off_thread_refusals.len()
        };
        Skipped {
            counted: self.unknown_count(),
            raised: self.raised.len(),
            refused: self.refusals.len(),
            outside,
            fast: FAST_CALLS.load(Ordering::Acquire),
            returns: RETURNS.load(Ordering::Acquire),
        }
    }

    fn translation_template(&mut self, component: &Value) -> Option<String> {
        #[cfg(test)]
        let fixed = self.translations.template.clone();
        #[cfg(not(test))]
        let fixed: Option<String> = None;
        if fixed.is_some() {
            return fixed;
        }
        self.backend.host().mod_translation_template(component)
    }

    /// `answer` is what the call of `route` with the Java operands `args` made. Hold its array.
    pub(super) fn translation_made(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        args: Option<&JObjectArray>,
        answer: &Value,
    ) -> Result<(), Fail> {
        if route.kind != RouteKind::Static
            || !makes(&route.member)
            || !matches!(answer, Value::Host(h) if h.kind() == HostKind::Component)
        {
            return Ok(());
        }
        let maker = CALLS.get().caller;
        if maker == 0 {
            return Ok(());
        }
        let Some(args) = args.filter(|args| !args.is_null()) else {
            return Ok(());
        };
        if env.get_array_length(args)? != 2 {
            return Ok(());
        }
        let array = env.get_object_array_element(args, 1)?;
        if !array.is_null()
            && self.is_instance_of(env, &array, OBJECTS)?
            && env.get_array_length(<&JObjectArray>::from(&array))? <= MAX_ARGUMENTS
        {
            let skipped = self.skipped();
            let open = &mut self.translations.open;
            if open.len() == MAX_OPEN {
                open.remove(0);
            }
            open.push(Open {
                component: answer.clone(),
                array: env.new_global_ref(&array)?,
                maker,
                skipped,
            });
        }
        env.delete_local_ref(array)?;
        Ok(())
    }

    /// `getString()` of a component held here. With `None` the call takes its route, and no
    /// component is open any more: this one may hold others, which the game prints with it.
    pub(super) fn live_translation<'l>(
        &mut self,
        env: &mut JNIEnv,
        route: &Route,
        receiver: Option<&Value>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if route.kind != RouteKind::Virtual || !reads(&route.member) {
            return Ok(None);
        }
        let mut open = std::mem::take(&mut self.translations.open);
        let Some(component) = receiver else {
            return Ok(None);
        };
        let Some(id) = self.handles.id(component) else {
            return Ok(None);
        };
        let known = self.translations.texts.get(&id).cloned();
        let at = open.iter().position(|open| open.component == *component);
        if known.is_none() && at.is_none() {
            return Ok(None);
        }
        // Asked at each read: a later selection or `Language.inject` ends both answers.
        let Some(template) = self.translation_template(component) else {
            return Ok(None);
        };
        let text = match (known, at) {
            (Some((original, text)), _) if original == template => text,
            (Some(_), _) => return Ok(None),
            (None, Some(at)) => {
                let held = open.swap_remove(at);
                if held.maker != CALLS.get().caller || held.skipped != self.skipped() {
                    return Ok(None);
                }
                let Some(args) = self.live_strings(env, held.array.as_obj())? else {
                    return Ok(None);
                };
                let Some(text) = StdHost::filled_translation(&template, &args) else {
                    return Ok(None);
                };
                self.translations.texts.insert(id, (template, text.clone()));
                text
            }
            (None, None) => return Ok(None),
        };
        self.translations.open = open;
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(
            Value::Ref(Some(text)),
            Arc::clone(&route.result),
        )))
    }

    /// The elements of the Java array now, when each is a `String`.
    fn live_strings(
        &mut self,
        env: &mut JNIEnv,
        array: &JObject,
    ) -> Result<Option<Vec<String>>, Fail> {
        let array = JObjectArray::from(env.new_local_ref(array)?);
        let mut texts = Vec::new();
        let mut remaining = MAX_ARGUMENT_BYTES;
        for index in 0..env.get_array_length(&array)? {
            let element = env.get_object_array_element(&array, index)?;
            if element.is_null() || !self.is_instance_of(env, &element, "java/lang/String")? {
                return Ok(None);
            }
            // Each UTF-16 unit needs at least one byte in UTF-8. Bound the temporary
            // allocation before decoding, then charge the actual UTF-8 length.
            let raw = env.get_raw();
            // SAFETY: element is a live local reference to a non-null java.lang.String.
            let units = unsafe {
                (**raw).GetStringLength.expect("JNI GetStringLength")(raw, element.as_raw())
            };
            if units as usize > remaining {
                return Ok(None);
            }
            // An unpaired surrogate has no text here.
            let Ok(text) = string_value(env, <&JString>::from(&element)) else {
                return Ok(None);
            };
            let Some(left) = remaining.checked_sub(text.len()) else {
                return Ok(None);
            };
            remaining = left;
            texts.push(text);
            env.delete_local_ref(element)?;
        }
        env.delete_local_ref(array)?;
        Ok(Some(texts))
    }
}

#[cfg(test)]
#[path = "live_translation_tests.rs"]
mod tests;
