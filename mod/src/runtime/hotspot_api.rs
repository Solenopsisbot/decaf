//! The game/loader models behind a resolved shim member. A session borrows the
//! seeded host exclusively and keeps its interpreter heap live across native
//! calls. Class initialization, handle allocation, and counted answers all
//! belong to that same runtime. There is no JVM or JNI dependency here.

use super::*;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// How the shim accesses a member. A constructor returns the initialized object
/// (some models replace an uninitialized receiver with a typed handle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Static,
    Virtual,
    Interface,
    Special,
    Constructor,
    GetStatic,
    PutStatic,
    GetField,
    PutField,
}

impl Access {
    /// The invoke opcode the instruction path passes to its taint and counting
    /// helpers. Only the invoke kinds can have a direct model.
    fn invoke_opcode(self) -> u8 {
        match self {
            Self::Virtual => 0xb6,
            Self::Special | Self::Constructor => 0xb7,
            Self::Interface => 0xb9,
            _ => 0xb8,
        }
    }

    fn site(self) -> jdk_call::Site {
        use jdk_call::Site;
        match self {
            Self::Static => Site::Static,
            Self::Virtual => Site::Virtual,
            Self::Interface => Site::Interface,
            Self::Special => Site::Special,
            Self::Constructor => Site::Construct,
            Self::GetStatic => Site::GetStatic,
            Self::PutStatic => Site::PutStatic,
            Self::GetField => Site::GetField,
            Self::PutField => Site::PutField,
        }
    }
}

/// Resolved once when native members are bound. IDs are local to this table,
/// which can be shared by multiple sessions. A stale or foreign ID is an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteId {
    table: u64,
    index: i32,
}

impl RouteId {
    /// Java int for this route within the table that issued it.
    pub fn index(self) -> i32 {
        self.index
    }
}

struct Route {
    access: Access,
    arguments: usize,
    method: MethodRef,
    /// The site's class name, `horizon/jdk/CallSite$Host<table>_<index>`.
    site_name: Box<str>,
    /// H9 (docs/hotspot/scale.md): the decoded call site, parsed the first time the
    /// general path runs this route. [`Routes::bind`] still builds the site's bytes, so
    /// a member it refuses is the same member, but keeping every parsed site cost a
    /// Fabric pack ~270 MiB and ~1.3 s at start for H3's ~170 000 members, few of which
    /// a pack ever calls.
    site: OnceLock<ClassFile>,
    fast: Option<DirectModel>,
}

impl Route {
    /// The route's decoded call site, built on first use. The same bytes [`Routes::bind`]
    /// checked, so they parse unless the parser itself regressed; that error is the call's.
    fn site(&self) -> Result<&ClassFile, NativeError> {
        if let Some(site) = self.site.get() {
            return Ok(site);
        }
        let m = &self.method;
        let (bytes, _) = jdk_call::build_site(
            &self.site_name,
            self.access.site(),
            &m.owner,
            &m.name,
            &m.descriptor,
        )?;
        let site = ClassFile::parse(&bytes)?;
        Ok(self.site.get_or_init(|| site))
    }
}

/// A dense, immutable-during-execution table of resolved members.
pub struct Routes {
    id: u64,
    entries: Vec<Route>,
}

impl Default for Routes {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            entries: Vec::new(),
        }
    }
}

impl Routes {
    /// Resolve an untrusted JNI int against this table.
    pub fn get(&self, index: i32) -> Option<RouteId> {
        self.entries.get(index as usize)?;
        Some(RouteId {
            table: self.id,
            index,
        })
    }

    /// Bind one method or field, retaining its decoded call site for the full
    /// dispatch path. These private sites consume no process-global JDK sites.
    pub fn bind(&mut self, access: Access, method: MethodRef) -> Result<RouteId, NativeError> {
        let descriptor = &method.descriptor;
        let field = matches!(
            access,
            Access::GetField | Access::PutField | Access::GetStatic | Access::PutStatic
        );
        let valid = descriptor_fits_classfile(descriptor)
            && if field {
                valid_field_descriptor(descriptor)
            } else {
                valid_method_descriptor(descriptor)
                    && (method.name == "<init>") == (access == Access::Constructor)
                    && method.name != "<clinit>"
                    && (access != Access::Constructor || return_desc(descriptor) == "V")
            };
        if !valid {
            return Err(NativeError::Metadata(format!(
                "invalid {access:?} member {method:?}"
            )));
        }
        let index = i32::try_from(self.entries.len()).map_err(|_| {
            NativeError::Metadata("model route table exceeds Java int range".into())
        })?;
        let id = RouteId {
            table: self.id,
            index,
        };
        // Mixin's refused constant-pool entries are cached by frame class name.
        let name = format!("horizon/jdk/CallSite$Host{}_{}", id.table, index);
        // Built here so a member the site cannot express is refused at bind time, as
        // before; parsed only when the general path first needs it (`Route::site`).
        jdk_call::build_site(
            &name,
            access.site(),
            &method.owner,
            &method.name,
            descriptor,
        )?;
        let arguments = match access {
            Access::PutField | Access::PutStatic => 1,
            Access::GetField | Access::GetStatic => 0,
            _ => arg_count(descriptor),
        };
        self.entries.push(Route {
            fast: DirectModel::resolve(access, &method),
            access,
            arguments,
            method,
            site_name: name.into_boxed_str(),
            site: OnceLock::new(),
        });
        Ok(id)
    }
}

// The verifier bounds array dimensions to 255 and the UTF8 entry to a u16.
// Enforce both before handing metadata to the interpreter's descriptor parser.
fn descriptor_fits_classfile(descriptor: &str) -> bool {
    descriptor.len() <= u16::MAX as usize
        && descriptor
            .as_bytes()
            .split(|&b| b != b'[')
            .all(|dims| dims.len() <= 255)
}

/// Exact leaves of the game-model dispatch. These only select an existing
/// model. A path that could call user code, escape a spec or change an array
/// goes through the full interpreter instruction.
#[derive(Clone, Copy)]
enum DirectModel {
    ContentBuilder,
    StringCodec,
    LoadedSpec,
    EnumCodec,
    ShapeUnion,
    /// An `Identifier`'s text accessors and its `fromNamespaceAndPath` factory,
    /// which only the host answers. The invoke instruction reaches the host
    /// after some eighty earlier arms, none of which these members match.
    IdentifierText,
    /// A registry's `containsKey(Identifier)`, which only the host answers.
    RegistryContains,
    /// Fabric Loader's own zero-argument getters, which only the host answers:
    /// `getInstance` and the directory reads on its instance.
    FabricLoader,
}

impl DirectModel {
    /// Whether the model can count. `Shapes.or` counts a shape it holds no
    /// geometry for, and the three host leaves count whatever the host counts
    /// (an identifier or registry entry it does not model). The others only
    /// allocate, read a spec or build a codec.
    fn may_count(self) -> bool {
        matches!(
            self,
            Self::ShapeUnion | Self::IdentifierText | Self::RegistryContains | Self::FabricLoader
        )
    }

    fn resolve(access: Access, m: &MethodRef) -> Option<Self> {
        match (
            access,
            m.owner.as_str(),
            m.name.as_str(),
            m.descriptor.as_str(),
        ) {
            (
                Access::Static,
                "net/minecraft/core/component/DataComponentType",
                "builder",
                "()Lnet/minecraft/core/component/DataComponentType$Builder;",
            )
            | (
                Access::Static,
                "net/fabricmc/fabric/api/attachment/v1/AttachmentRegistry",
                "builder",
                "()Lnet/fabricmc/fabric/api/attachment/v1/AttachmentRegistry$Builder;",
            ) => Some(Self::ContentBuilder),
            (
                Access::Static,
                "net/minecraft/network/codec/ByteBufCodecs",
                "stringUtf8",
                "(I)Lnet/minecraft/network/codec/StreamCodec;",
            ) => Some(Self::StringCodec),
            (Access::Virtual, "net/neoforged/neoforge/common/ModConfigSpec", "isLoaded", "()Z") => {
                Some(Self::LoadedSpec)
            }
            (
                Access::Static,
                "net/minecraft/util/StringRepresentable",
                "fromEnum",
                "(Ljava/util/function/Supplier;)Lnet/minecraft/util/StringRepresentable$EnumCodec;",
            ) => Some(Self::EnumCodec),
            (Access::Static, voxel_shape::SHAPES, "or", voxel_shape::OR_ARRAY_DESC) => {
                Some(Self::ShapeUnion)
            }
            (
                Access::Virtual,
                "net/minecraft/resources/Identifier",
                "getPath" | "getNamespace" | "toString",
                "()Ljava/lang/String;",
            )
            | (
                Access::Static,
                "net/minecraft/resources/Identifier",
                "fromNamespaceAndPath",
                "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
            ) => Some(Self::IdentifierText),
            (
                // `DefaultedRegistry` is an interface, so the bridge binds it as one.
                Access::Virtual | Access::Interface,
                "net/minecraft/core/Registry" | "net/minecraft/core/DefaultedRegistry",
                "containsKey",
                "(Lnet/minecraft/resources/Identifier;)Z",
            ) => Some(Self::RegistryContains),
            (
                Access::Static,
                "net/fabricmc/loader/api/FabricLoader",
                "getInstance",
                "()Lnet/fabricmc/loader/api/FabricLoader;",
            )
            | (
                Access::Virtual | Access::Interface,
                "net/fabricmc/loader/api/FabricLoader",
                "getGameDir" | "getConfigDir" | "getModsDir",
                "()Ljava/nio/file/Path;",
            ) => Some(Self::FabricLoader),
            _ => None,
        }
    }
}

/// How a bridge reports a failed [`HostContext::call`] to Java.
#[derive(Debug)]
pub enum Failure {
    /// A Java exception the model threw. The mod may catch it, exactly as it
    /// could catch the one the real game throws.
    Throw {
        class: String,
        message: Option<String>,
    },
    /// Decaf can't give the Java answer. The bridge raises `decaf.rt.Refused`,
    /// which the mod must not observe as a modelled result. The error says why.
    Refuse(NativeError),
}

/// Split a call's error into a Java exception and a refusal. Only
/// [`NativeError::UncaughtException`] is a Java answer.
///
/// [`NativeError::UnknownValueUsed`] (#705) is always a refusal: a model read
/// through, or the call returned, the placeholder of a counted call, so no Java
/// answer exists. Throwing a Java exception for it instead would hand the mod a
/// `catch` path the real game never takes.
pub fn classify(error: NativeError) -> Failure {
    match error {
        NativeError::UncaughtException { class, message, .. } => Failure::Throw { class, message },
        refused @ NativeError::UnknownValueUsed { .. } => Failure::Refuse(refused),
        other => Failure::Refuse(other),
    }
}

impl Runtime<'_, StdHost> {
    /// Whether a member can be answered from the host alone: this runtime holds
    /// no jar class and no mixin, and the host has no uncertain collection that
    /// a read through it would have to count.
    fn plain_host_site(&self) -> bool {
        self.classes.is_empty()
            && self.linked.is_empty()
            && !self.has_any_uncertain_collection()
            && !self.has_game_member_mixins()
            && self.mixin_index.failed_required_targets.is_empty()
    }

    /// The host's answer to a member nothing else models. The session's direct
    /// path runs the instruction's post-dispatch steps around it, so a call that
    /// counts taints and is marked exactly as on the general route.
    fn plain_host_call(
        &mut self,
        m: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        match receiver {
            Some(receiver) => self.invoke_host_instance(m, receiver, args),
            None => self.invoke_host_static(m, args),
        }
    }
}

/// A live model session. Its runtime owns the fields, arrays, class state and
/// allocation counters for every call in the scope of [`with_host_context`].
pub struct HostContext<'call, 'host> {
    runtime: &'call mut Runtime<'host, StdHost>,
    routes: &'call Routes,
    /// The session's poison mark ([`HostSession::poisoned`]); `None` for a context that
    /// [`with_host_context`] opened, whose runtime ends with it.
    poisoned: Option<&'call mut Option<String>>,
}

/// A movable, exclusively accessed session for a native bridge. Keep it under
/// the bridge lock and borrow a context for each JNI entry. The heap stays
/// loaded until the next tick boundary or explicit finish.
pub struct HostSession {
    // Drop order matters: destroy the borrower before releasing its backing.
    runtime: Option<Box<Runtime<'static, StdHost>>>,
    backing: BackingAllocation,
    routes: Arc<Routes>,
    /// Set when a panic unwound out of a model call ([`HostContext::guarded`]), with the
    /// panic's message. The unwind skipped the interpreter's own bookkeeping (a failed class
    /// initialiser's rollback, the call depth, the stack walk), so the runtime's state is
    /// whatever it left: every later call refuses (an error the embedder counts) instead of
    /// answering from it, and the session does not store it ([`Self::finish`]). A refused
    /// disk-backed jar read (lazyjars, `jar_bytes`) is such a panic.
    poisoned: Option<String>,
}

struct Backing {
    jar: NativeJar,
    host: StdHost,
    callbacks: CallbackInfos,
}

// Runtime is also used on the interpreter stack, where it borrows all three
// objects. Keep its owner at a stable address here. No live Box points at the
// allocation while the runtime has exclusive references into it.
struct BackingAllocation(std::ptr::NonNull<Backing>);

// SAFETY: the allocation has one owner. The Runtime and all backing data must
// independently be Send. The API only lends a context under an exclusive borrow.
unsafe impl Send for BackingAllocation where Backing: Send {}

impl Drop for BackingAllocation {
    fn drop(&mut self) {
        // SAFETY: created by Box::leak, freed exactly once, after runtime drops.
        unsafe { drop(Box::from_raw(self.0.as_ptr())) }
    }
}

impl HostSession {
    pub fn new(jar: NativeJar, host: StdHost, routes: Arc<Routes>) -> Self {
        let backing = Box::new(Backing {
            jar,
            host,
            callbacks: CallbackInfos::new(),
        });
        let mut session = Self {
            runtime: None,
            backing: BackingAllocation(std::ptr::NonNull::from(Box::leak(backing))),
            routes,
            poisoned: None,
        };
        session.open();
        session
    }

    fn open(&mut self) {
        assert!(self.runtime.is_none());
        // SAFETY: the previous Runtime has been dropped. No references into
        // backing are exposed independently of borrowing this session. Moving
        // the session moves only the pointer. The private 'static lifetime
        // ends before backing is reborrowed or freed, including on unwind.
        let backing = unsafe { &mut *self.backing.0.as_ptr() };
        let mut runtime = backing.jar.persistent_runtime(
            &mut backing.host,
            &mut backing.callbacks,
            &ExecutionBudget::UNBOUNDED,
        );
        runtime.adopt_resident_heap();
        self.runtime = Some(Box::new(runtime));
    }

    /// Short borrow for one or more JNI calls. This builds no runtime or heap.
    pub fn enter(&mut self) -> HostContext<'_, 'static> {
        HostContext {
            runtime: self.runtime.as_deref_mut().expect("open model session"),
            routes: &self.routes,
            poisoned: Some(&mut self.poisoned),
        }
    }

    /// Why the session stopped answering, if a panic unwound out of one of its calls (see
    /// the `poisoned` field).
    pub fn poisoned(&self) -> Option<&str> {
        self.poisoned.as_deref()
    }

    /// The error every call of a poisoned session answers.
    fn poisoned_error(why: &str) -> NativeError {
        NativeError::Metadata(format!(
            "model session poisoned by an earlier panic, refusing: {why}"
        ))
    }

    /// The session's route table, to read an index against it or to hand the
    /// same table to the session that follows this one.
    pub fn routes(&self) -> &Arc<Routes> {
        &self.routes
    }

    /// The session's route table, to bind a member the first time an embedder
    /// calls it (H2, `docs/hotspot/bridge.md`). `None` while any other owner
    /// shares the table: a route bound then would be missing from its copy.
    pub fn routes_mut(&mut self) -> Option<&mut Routes> {
        Arc::get_mut(&mut self.routes)
    }

    /// The host, mutably, for as long as the session is borrowed: for an
    /// embedder that makes host calls of its own between model calls, such as a
    /// native bridge's direct paths and its counting checks.
    pub fn host_mut(&mut self) -> &mut StdHost {
        self.runtime
            .as_deref_mut()
            .expect("open model session")
            .host
    }

    fn store(&mut self) -> Result<(), NativeError> {
        let mut runtime = self.runtime.take().expect("open model session");
        let class_state = runtime.persist_class_state();
        let io_state = runtime.persist_io_state();
        runtime.persist_resident_heap()?;
        class_state.and(io_state)
    }

    /// Tick boundary. Persist rooted state, run the interpreter's threshold
    /// check, and adopt the resulting heap, including after a capacity error.
    pub fn collection_point(&mut self) -> Result<(), NativeError> {
        if let Some(why) = &self.poisoned {
            return Err(Self::poisoned_error(why));
        }
        let result = self.store();
        self.open();
        result
    }

    /// Commit the last tick and recover the host for ordinary interpreter use.
    ///
    /// A poisoned session stores nothing and gives no host back: what a panic left is not
    /// handed on to run again.
    pub fn finish(mut self) -> Result<StdHost, NativeError> {
        if let Some(why) = &self.poisoned {
            return Err(Self::poisoned_error(why));
        }
        self.store()?;
        // SAFETY: store dropped the last runtime borrowing the allocation.
        let backing = unsafe { self.backing.0.as_mut() };
        Ok(std::mem::take(&mut backing.host))
    }
}

/// Open the heap once for a sequence of calls, then return it to the host.
/// Mutations made before a Java exception are committed too. The result is
/// rooted through the final heap store. Use [`HostContext::retain`] for other
/// live external handles when returning to the interpreter between sessions.
pub fn with_host_context(
    jar: &NativeJar,
    host: &mut StdHost,
    routes: &Routes,
    action: impl FnOnce(&mut HostContext<'_, '_>) -> Result<Value, NativeError>,
) -> Result<Value, NativeError> {
    jar.with_persistent_runtime(host, &[], |runtime| {
        action(&mut HostContext {
            runtime,
            routes,
            poisoned: None,
        })
    })
}

impl HostContext<'_, '_> {
    pub fn host(&self) -> &StdHost {
        self.runtime.host
    }

    /// Install the same live level, clock and server facts used by game listeners.
    pub fn set_game_event_firing(&mut self, firing: Option<events::EventFiring>) {
        self.runtime.host.set_game_event_firing(firing);
    }

    /// Keep an externally held handle live through subsequent heap stores.
    pub fn retain(&mut self, value: &Value) {
        self.runtime.host.retain(value);
    }

    pub fn release(&mut self, value: &Value) {
        self.runtime.host.release(value);
    }

    /// Import a verified Java array's elements, in index order. The bridge is
    /// responsible for synchronizing Java writes before a model observes them.
    pub fn array(&mut self, descriptor: &str, elements: Vec<Value>) -> Result<Value, NativeError> {
        if !descriptor.starts_with('[')
            || !descriptor_fits_classfile(descriptor)
            || !valid_field_descriptor(descriptor)
        {
            return Err(NativeError::Metadata(format!(
                "invalid array descriptor {descriptor}"
            )));
        }
        Ok(self.runtime.new_array_value(descriptor, elements))
    }

    /// Elements of a runtime-owned array. An opaque handle has no readable row.
    pub fn array_elements<'a>(&'a self, array: &Value) -> Option<Cow<'a, [Value]>> {
        self.runtime.owned_array(array)
    }

    /// Allocate the receiver for a mod object or superclass constructor using
    /// the same number space as all model allocations.
    pub fn allocate(&mut self, class: &str) -> Result<Value, NativeError> {
        self.guarded(|cx| {
            cx.runtime.ensure_initialized(class)?;
            cx.runtime.allocate_new(class)
        })
    }

    /// Run `body`, which may run the model (class initialisers, interpreted members), unless
    /// the session is poisoned ([`HostSession`]'s `poisoned`), and poison it if a panic
    /// unwinds out of `body`. The panic itself carries on to the caller, which decides how
    /// to count it (Decaf-on-HotSpot's bridge counts it in the launch's verdict); every
    /// later call refuses with an error instead of running on what the unwind left.
    fn guarded<T>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, NativeError>,
    ) -> Result<T, NativeError> {
        if let Some(Some(why)) = self.poisoned.as_deref() {
            return Err(HostSession::poisoned_error(why));
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(self))) {
            Ok(answer) => answer,
            Err(payload) => {
                if let Some(slot) = self.poisoned.as_deref_mut() {
                    let why = payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                        .unwrap_or_else(|| "a panic without a message".to_owned());
                    *slot = Some(why);
                }
                std::panic::resume_unwind(payload)
            }
        }
    }

    /// Invoke a prebound member. A constructor accepts either an already
    /// allocated receiver or `None` for a fresh allocation of its owner.
    pub fn call(
        &mut self,
        id: RouteId,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let result = self.call_keeping_placeholder(id, receiver, args)?;
        // #705: a counted reference result is a placeholder that refuses every use.
        // The bridge must not hand it to Java as a real object, so refuse it here.
        // The call is already counted; the error names it.
        refuse_unknown_value(&result)?;
        Ok(result)
    }

    /// [`Self::call`], except that a counted reference result comes back as its
    /// placeholder (`HostKind::UnknownValue`, naming the counted call) instead of
    /// being refused. Every operand check is the same. For an embedder that hands
    /// Java an object which itself refuses every use of the placeholder: H2's
    /// HotSpot bridge (`docs/hotspot/bridge.md`, "Placeholders"). Anything else
    /// that would hand the value to Java as a real object calls [`Self::call`].
    pub fn call_keeping_placeholder(
        &mut self,
        id: RouteId,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        self.guarded(|cx| cx.call_unguarded(id, receiver, args))
    }

    /// [`Self::call_keeping_placeholder`]'s body, run by [`Self::guarded`].
    fn call_unguarded(
        &mut self,
        id: RouteId,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let route = self
            .routes
            .entries
            .get(id.index as usize)
            .filter(|_| id.table == self.routes.id)
            .ok_or_else(|| NativeError::Metadata("unknown model route".into()))?;
        let m = &route.method;
        let instance = !matches!(
            route.access,
            Access::Static | Access::GetStatic | Access::PutStatic
        );
        if args.len() != route.arguments
            || (route.access != Access::Constructor && receiver.is_some() != instance)
        {
            return Err(NativeError::Metadata(format!("invalid operands for {m:?}")));
        }
        // #705: every instruction that uses a receiver (`invoke*` including a
        // constructor's `invokespecial`, `getfield`, `putfield`) refuses a counted
        // placeholder before it dispatches. Do the same before either path runs.
        if let Some(value) = receiver {
            refuse_unknown_value(value)?;
        }
        self.runtime.refuse_exhausted_allocations(&m.owner)?;
        // A released JNI handle may outlive the fields it named. Refuse before
        // a fluent model can recreate fields on an allocation the GC freed.
        if self.runtime.host.freed_object_ranges() != 0
            || self.runtime.host.freed_menu_objects.ranges() != 0
        {
            for operand in receiver.into_iter().chain(args) {
                self.runtime.refuse_collected(operand, m)?;
            }
        }
        let result = self.dispatch(route, receiver, args)?;
        self.runtime.refuse_exhausted_allocations(&m.owner)?;
        Ok(result)
    }

    fn dispatch(
        &mut self,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let m = &route.method;
        let rt = &mut self.runtime;
        // An empty model jar has no overrides, merged members, or jar class
        // initializers. The two operations that read through references apply
        // the same receiver/array-element uncertainty check as the instruction.
        // The factories neither inspect a collection nor invoke their callback.
        //
        // A direct model answers through the same post-dispatch steps the
        // instruction takes (`finish_invoke_dispatch`, `taint_thrown_call`), so a
        // model that counts (an unmodelled shape in `Shapes.or`) taints what the
        // counted call could reach (#718) and marks its result (#705) exactly as
        // the general route would. Every pattern below requires concrete model
        // operands, so an unknown-value argument always takes the general route,
        // which refuses it.
        if let Some(fast) = route.fast
            && rt.classes.is_empty()
            && rt.linked.is_empty()
        {
            let op = route.access.invoke_opcode();
            let unknown_before = rt.host.counted_unknown_calls();
            // The per-method baseline builds a key, so only a model that can
            // count pays for it.
            let method_before = fast
                .may_count()
                .then(|| rt.counted_boundary_calls(m, op, receiver));
            let answer = Self::direct(rt, fast, m, receiver, args);
            let method_counted = |rt: &Runtime<'_, StdHost>| {
                if rt.host.counted_unknown_calls() == unknown_before {
                    return false;
                }
                debug_assert!(method_before.is_some(), "{m:?} counted");
                // A model that was not expected to count taints as the method's own count.
                method_before
                    .is_none_or(|before| rt.counted_boundary_calls(m, op, receiver) > before)
            };
            match answer {
                // Nothing counted: of the instruction's post-dispatch steps only the
                // static-graph cache drop applies. No direct model returns an
                // `Optional` or a log4j level array (`resolve` fixes the descriptors),
                // and only a counted answer is marked or taints.
                Ok(Some(value)) if rt.host.counted_unknown_calls() == unknown_before => {
                    debug_assert!(empty_optional_for(&m.descriptor).is_none());
                    rt.invalidate_static_graph_after_known_call(unknown_before, args);
                    return Ok(value);
                }
                Ok(Some(value)) => {
                    let counted = method_counted(rt);
                    return rt.finish_invoke_dispatch(
                        m,
                        false,
                        receiver,
                        args,
                        unknown_before,
                        counted,
                        // These owners are not collections: the instruction takes
                        // no `modCount` token and no synchronized sub-list tag.
                        None,
                        0,
                        value,
                    );
                }
                Ok(None) => {}
                Err(error) => {
                    let counted = method_counted(rt);
                    rt.taint_thrown_call(m, false, counted, receiver, args, unknown_before);
                    return Err(error);
                }
            }
        }
        Self::general(rt, route, receiver, args)
    }

    /// The model a [`DirectModel`] selects, or `None` to take the general route.
    fn direct(
        rt: &mut Runtime<'_, StdHost>,
        fast: DirectModel,
        m: &MethodRef,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Option<Value>, NativeError> {
        let identifier = |value: &Value| matches!(value, Value::Host(handle) if handle.kind() == HostKind::Identifier);
        Ok(match (fast, receiver, args) {
            (DirectModel::ContentBuilder, None, []) => rt.content_builder_call(m, None, args)?,
            (DirectModel::StringCodec, None, [Value::Int(_)]) => stream_codec::static_call(m, args),
            (DirectModel::EnumCodec, None, [Value::Host(h)]) if h.kind() == HostKind::Callback => {
                rt.invoke_game_codec_factory(m)
            }
            (DirectModel::LoadedSpec, Some(v), [])
                if jar_object::object_class(v) == Some(m.owner.as_str())
                    && rt.uncertain_identity_root(v, m).is_none() =>
            {
                jar_object::object_key(v).and_then(|key| rt.mcs_loaded_answer(key))
            }
            (DirectModel::ShapeUnion, None, [Value::Host(shape), rest])
                if shape.kind() == HostKind::VoxelShape
                    && rt.owned_array(rest).is_some_and(|values| {
                        values.iter().all(|v| {
                            matches!(v, Value::Host(h) if h.kind() == HostKind::VoxelShape)
                                && rt.uncertain_identity_root(v, m).is_none()
                        })
                    }) =>
            {
                rt.shape_union(m, args)?
            }
            // Only an identifier, or a string, is an operand the host knows.
            // Anything else keeps the full instruction.
            (DirectModel::IdentifierText, receiver, args)
                if receiver.is_none_or(identifier)
                    && args
                        .iter()
                        .all(|arg| matches!(arg, Value::Ref(_)) || identifier(arg))
                    && rt.plain_host_site() =>
            {
                Some(rt.plain_host_call(m, receiver, args)?)
            }
            (DirectModel::RegistryContains, Some(receiver @ Value::Host(registry)), [key])
                if registry.kind() == HostKind::Registry
                    && identifier(key)
                    && rt.plain_host_site() =>
            {
                Some(rt.plain_host_call(m, Some(receiver), args)?)
            }
            // The loader's instance is a handle the host minted, and these
            // getters take no argument.
            (DirectModel::FabricLoader, receiver, [])
                if receiver.is_none_or(|receiver| {
                    matches!(receiver, Value::Host(instance) if instance.kind() == HostKind::FabricLoaderInstance)
                }) && rt.plain_host_site() =>
            {
                Some(rt.plain_host_call(m, receiver, args)?)
            }
            _ => None,
        })
    }

    /// The interpreter's own instruction, run from the route's prepared call site.
    fn general(
        rt: &mut Runtime<'_, StdHost>,
        route: &Route,
        receiver: Option<&Value>,
        args: &[Value],
    ) -> Result<Value, NativeError> {
        let m = &route.method;
        let file = route.site()?;
        let allocated;
        let receiver = if route.access == Access::Constructor && receiver.is_none() {
            rt.ensure_initialized(&m.owner)?;
            allocated = rt.allocate_new(&m.owner)?;
            Some(&allocated)
        } else {
            receiver
        };
        let mut values;
        let operands = if let Some(v) = receiver {
            values = Vec::with_capacity(args.len() + 1);
            values.push(v.clone());
            values.extend_from_slice(args);
            &values
        } else {
            args
        };
        rt.check_shape_probes =
            rt.host.has_retained_shape_probes() || operands.iter().any(is_shape_probe);
        rt.run_site_frame(
            m,
            operands,
            &file.name,
            &file.methods[0].descriptor,
            Some(file),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::events::{EventContext, EventFacade, EventFiring, GameEvent};

    fn bind(
        routes: &mut Routes,
        access: Access,
        owner: &str,
        name: &str,
        descriptor: &str,
    ) -> RouteId {
        routes
            .bind(
                access,
                MethodRef {
                    owner: owner.into(),
                    name: name.into(),
                    descriptor: descriptor.into(),
                },
            )
            .unwrap()
    }

    /// Binds a member twice: the route the session answers from its leaf, and
    /// the same route with the leaf removed, which takes the full instruction.
    fn bind_leaf_and_general(
        routes: &mut Routes,
        access: Access,
        owner: &str,
        name: &str,
        descriptor: &str,
    ) -> (RouteId, RouteId) {
        let leaf = bind(routes, access, owner, name, descriptor);
        let general = bind(routes, access, owner, name, descriptor);
        routes.entries[general.index as usize].fast = None;
        (leaf, general)
    }

    /// The `Identifier` and registry leaves answer exactly what the full
    /// instruction answers, in a fresh session and with a game event firing:
    /// the same value or error, and the same counted calls.
    #[test]
    fn identifier_and_registry_leaves_answer_as_the_instruction_does() {
        let ident = "net/minecraft/resources/Identifier";
        let registry = "net/minecraft/core/Registry";
        let defaulted = "net/minecraft/core/DefaultedRegistry";
        let contains = "(Lnet/minecraft/resources/Identifier;)Z";
        let factory = "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;";
        let loader = "net/fabricmc/loader/api/FabricLoader";
        let mut routes = Routes::default();
        let get_instance = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            loader,
            "getInstance",
            "()Lnet/fabricmc/loader/api/FabricLoader;",
        );
        let game_dir = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            loader,
            "getGameDir",
            "()Ljava/nio/file/Path;",
        );
        let get_path = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            ident,
            "getPath",
            "()Ljava/lang/String;",
        );
        let get_namespace = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            ident,
            "getNamespace",
            "()Ljava/lang/String;",
        );
        let to_string = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            ident,
            "toString",
            "()Ljava/lang/String;",
        );
        let from_parts = bind_leaf_and_general(
            &mut routes,
            Access::Static,
            ident,
            "fromNamespaceAndPath",
            factory,
        );
        let contains_registry = bind_leaf_and_general(
            &mut routes,
            Access::Virtual,
            registry,
            "containsKey",
            contains,
        );
        // `DefaultedRegistry` is an interface, which is how the bridge binds it.
        let contains_defaulted = bind_leaf_and_general(
            &mut routes,
            Access::Interface,
            defaulted,
            "containsKey",
            contains,
        );
        let stone = Value::Host(HostRef::new(HostKind::Identifier, "minecraft:stone"));
        let text = |s: &str| Value::Ref(Some(s.into()));
        let mut host = StdHost::new();
        let items = host
            .get_static(&MethodRef {
                owner: "net/minecraft/core/registries/BuiltInRegistries".into(),
                name: "ITEM".into(),
                descriptor: "Lnet/minecraft/core/DefaultedRegistry;".into(),
            })
            .unwrap();
        let loader_instance = host
            .invoke(
                &MethodRef {
                    owner: loader.into(),
                    name: "getInstance".into(),
                    descriptor: "()Lnet/fabricmc/loader/api/FabricLoader;".into(),
                },
                &[],
            )
            .unwrap();
        let jar = NativeJar::default();
        with_host_context(&jar, &mut host, &routes, |ctx| {
            // Each case: the leaf's route, the same member without its leaf,
            // the operands, and whether the leaf's shape covers them.
            let cases: [(RouteId, RouteId, Option<Value>, Vec<Value>, bool); 12] = [
                (get_instance.0, get_instance.1, None, vec![], true),
                (
                    game_dir.0,
                    game_dir.1,
                    Some(loader_instance.clone()),
                    vec![],
                    true,
                ),
                (get_path.0, get_path.1, Some(stone.clone()), vec![], true),
                (
                    get_namespace.0,
                    get_namespace.1,
                    Some(stone.clone()),
                    vec![],
                    true,
                ),
                (to_string.0, to_string.1, Some(stone.clone()), vec![], true),
                (
                    from_parts.0,
                    from_parts.1,
                    None,
                    vec![text("minecraft"), text("stone")],
                    true,
                ),
                // A null namespace is the host's exception to answer.
                (
                    from_parts.0,
                    from_parts.1,
                    None,
                    vec![Value::Ref(None), text("stone")],
                    true,
                ),
                // An empty path is not an identifier the host accepts.
                (
                    from_parts.0,
                    from_parts.1,
                    None,
                    vec![text("minecraft"), text("")],
                    true,
                ),
                (
                    contains_registry.0,
                    contains_registry.1,
                    Some(items.clone()),
                    vec![stone.clone()],
                    true,
                ),
                (
                    contains_defaulted.0,
                    contains_defaulted.1,
                    Some(items.clone()),
                    vec![stone.clone()],
                    true,
                ),
                // An argument the leaf does not recognise takes the full instruction.
                (
                    contains_registry.0,
                    contains_registry.1,
                    Some(items.clone()),
                    vec![Value::Int(3)],
                    false,
                ),
                (
                    contains_defaulted.0,
                    contains_defaulted.1,
                    Some(items.clone()),
                    vec![Value::Int(3)],
                    false,
                ),
            ];
            for (leaf, general, receiver, args, covered) in &cases {
                for firing in [false, true] {
                    ctx.set_game_event_firing(firing.then(|| {
                        EventFiring::new(
                            GameEvent::ServerTickEnd,
                            Arc::new(EventFacade::default()),
                            EventContext::default(),
                        )
                    }));
                    let before = ctx.host().unknown_host_call_count();
                    // A covered call runs no interpreter frame.
                    let frame = ctx.runtime.next_frame_id;
                    let direct = format!("{:?}", ctx.call(*leaf, receiver.as_ref(), args));
                    let leaf_frames = ctx.runtime.next_frame_id - frame;
                    let direct_counted = ctx.host().unknown_host_call_count() - before;
                    // The comparison route, the same member with its leaf
                    // removed, always runs one.
                    let before = ctx.host().unknown_host_call_count();
                    let general = format!("{:?}", ctx.call(*general, receiver.as_ref(), args));
                    let general_counted = ctx.host().unknown_host_call_count() - before;
                    assert_eq!(
                        leaf_frames == 0,
                        *covered,
                        "the leaf took a frame, or did not decline ({receiver:?} {args:?})"
                    );
                    assert!(
                        ctx.runtime.next_frame_id > frame,
                        "no instruction frame ran"
                    );
                    assert_eq!(
                        direct, general,
                        "leaf and instruction differ ({receiver:?} {args:?}, firing {firing})"
                    );
                    assert_eq!(
                        direct_counted, general_counted,
                        "counted calls differ ({receiver:?} {args:?})"
                    );
                }
            }
            ctx.set_game_event_firing(None);
            // An uncertain collection anywhere in the host sends every call down
            // the full instruction, which still answers the same.
            let unrelated = ctx.allocate("java/util/IdentityHashMap")?;
            ctx.runtime.mark_collection_uncertain(&unrelated);
            assert!(ctx.runtime.collection_uncertain(&unrelated));
            let direct = ctx.call(get_path.0, Some(&stone), &[])?;
            let general = ctx.call(get_path.1, Some(&stone), &[])?;
            assert_eq!(direct, general);
            Ok(Value::Void)
        })
        .unwrap();
    }

    #[test]
    fn unrelated_uncertainty_keeps_direct_dispatch_and_matching_counts() {
        let spec = "net/neoforged/neoforge/common/ModConfigSpec";
        let builder = format!("{spec}$Builder");
        let mut routes = Routes::default();
        let new = bind(&mut routes, Access::Constructor, &builder, "<init>", "()V");
        let build = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "build",
            &format!("()L{spec};"),
        );
        let fast = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        let general = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        routes.entries[general.index as usize].fast = None;
        with_host_context(&NativeJar::default(), &mut StdHost::new(), &routes, |ctx| {
            let builder = ctx.call(new, None, &[])?;
            let spec = ctx.call(build, Some(&builder), &[])?;
            let unrelated = ctx.allocate("java/util/IdentityHashMap")?;
            ctx.runtime.mark_collection_uncertain(&unrelated);
            assert!(ctx.runtime.collection_uncertain(&unrelated));
            let frame = ctx.runtime.next_frame_id;
            let direct = ctx.call(fast, Some(&spec), &[])?;
            assert_eq!(ctx.runtime.next_frame_id, frame);
            assert_eq!(ctx.call(general, Some(&spec), &[])?, direct);
            assert!(ctx.runtime.next_frame_id > frame);
            assert_eq!(ctx.host().unknown_host_call_count(), 0);
            // Directly tainting the receiver must still take the counted path.
            ctx.runtime.mark_collection_uncertain(&spec);
            let counted = ctx.call(fast, Some(&spec), &[])?;
            assert_eq!(ctx.host().unknown_host_call_count(), 1);
            assert_eq!(ctx.call(general, Some(&spec), &[])?, counted);
            assert_eq!(ctx.host().unknown_host_call_count(), 2);
            Ok(Value::Void)
        })
        .unwrap();
    }

    #[test]
    fn config_constructor_define_build_and_read_share_the_heap() {
        let spec = "net/neoforged/neoforge/common/ModConfigSpec";
        let builder = format!("{spec}$Builder");
        let mut routes = Routes::default();
        let new = bind(&mut routes, Access::Constructor, &builder, "<init>", "()V");
        let comment = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "comment",
            &format!("(Ljava/lang/String;)L{builder};"),
        );
        let define = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "define",
            &format!("(Ljava/lang/String;Z)L{spec}$BooleanValue;"),
        );
        let build = bind(
            &mut routes,
            Access::Virtual,
            &builder,
            "build",
            &format!("()L{spec};"),
        );
        let default = bind(
            &mut routes,
            Access::Virtual,
            &format!("{spec}$ConfigValue"),
            "getDefault",
            "()Ljava/lang/Object;",
        );
        let get = bind(
            &mut routes,
            Access::Virtual,
            &format!("{spec}$BooleanValue"),
            "getAsBoolean",
            "()Z",
        );
        let loaded = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        let mut host = StdHost::new();
        let jar = NativeJar::default();
        let value = with_host_context(&jar, &mut host, &routes, |ctx| {
            let builder = ctx.call(new, None, &[])?;
            assert_eq!(ctx.call(comment, Some(&builder), &[Value::Ref(Some("Map options".into()))])?, builder);
            let value = ctx.call(define, Some(&builder), &[Value::Ref(Some("showMap".into())), Value::Int(1)])?;
            assert!(matches!(ctx.call(get, Some(&value), &[]), Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/NullPointerException"));
            let spec = ctx.call(build, Some(&builder), &[])?;
            assert_eq!(ctx.call(loaded, Some(&spec), &[])?, Value::Int(0));
            assert!(matches!(ctx.call(get, Some(&value), &[]), Err(NativeError::UncaughtException { class, .. }) if class == "java/lang/IllegalStateException"));
            assert_eq!(ctx.call(default, Some(&value), &[])?, Value::Boxed(Boxed::Boolean(true)));
            Ok(value)
        }).unwrap();
        // A later interpreter call sees what the external engine built.
        assert_eq!(
            jar.invoke_virtual_with_args(
                &format!("{spec}$ConfigValue"),
                "getDefault",
                "()Ljava/lang/Object;",
                value,
                &[],
                &mut host
            )
            .unwrap(),
            Value::Boxed(Boxed::Boolean(true))
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    #[test]
    fn neoforge_listener_keeps_its_constructor_field_until_the_game_posts() {
        let jar =
            NativeJar::from_bytes(crate::runtime::neoforge_bus::fixture_tests::fixture_jar_bytes()).unwrap();
        let mut host = jar.seed_host(StdHost::new().with_environment_type("SERVER"));
        let mut routes = Routes::default();
        let new = bind(
            &mut routes,
            Access::Constructor,
            "demo/TickConsumer",
            "<init>",
            "(Ljava/lang/String;)V",
        );
        let register = bind(
            &mut routes,
            Access::Interface,
            "net/neoforged/bus/api/IEventBus",
            "addListener",
            "(Ljava/util/function/Consumer;)V",
        );
        with_host_context(&jar, &mut host, &routes, |ctx| {
            for name in ["first", "second"] {
                let consumer = ctx.call(new, None, &[Value::Ref(Some(name.into()))])?;
                ctx.call(
                    register,
                    Some(&crate::runtime::neoforge_bus::game_bus()),
                    &[consumer],
                )?;
            }
            Ok(Value::Void)
        })
        .unwrap();
        let listeners = host.game_listeners(&jar, true).listeners;
        assert_eq!(listeners.len(), 2);
        let mut firing = EventFiring::new(
            GameEvent::ServerTickEnd,
            Arc::new(EventFacade::default()),
            EventContext::default(),
        );
        for listener in listeners {
            assert_eq!(listener.event, GameEvent::ServerTickEnd);
            assert!(
                jar.run_game_listener(
                    &listener,
                    &mut firing,
                    &mut host,
                    &ExecutionBudget::UNBOUNDED
                )
                .unwrap()
                .ran
            );
        }
        assert_eq!(
            host.take_stdout().lines().collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert_eq!(host.unknown_host_call_count(), 0);
    }

    /// Re-measured for #705. Before it, the interpreter answered a missing
    /// array-returning method with the counted neutral `[I` placeholder and the
    /// route returned that value. On `main` the same interpreter call answers an
    /// `UnknownValue` (still counted once), and the route refuses it rather than
    /// hand the placeholder to Java. A primitive result keeps the counted
    /// neutral answer on both paths.
    #[test]
    fn unknown_results_and_strict_error_use_the_hosts_policy() {
        let jar = NativeJar::default();
        let mut routes = Routes::default();
        let missing = MethodRef {
            owner: "example/Missing".into(),
            name: "lookup".into(),
            descriptor: "()[I".into(),
        };
        let scalar = MethodRef {
            descriptor: "()I".into(),
            ..missing.clone()
        };
        let call = routes.bind(Access::Static, missing.clone()).unwrap();
        let scalar_call = routes.bind(Access::Static, scalar.clone()).unwrap();
        let mut host = StdHost::new();
        let mut control = StdHost::new();
        let invoke = |r: &MethodRef, host: &mut StdHost| {
            jar.invoke_static_site_with_args(&r.owner, &r.name, &r.descriptor, &[], host)
        };
        let expected = invoke(&missing, &mut control).unwrap();
        assert_eq!(unknown_value_call(&expected).as_ref(), Some(&missing));
        let expected_scalar = invoke(&scalar, &mut control).unwrap();
        let result = with_host_context(&jar, &mut host, &routes, |ctx| {
            let refused = ctx.call(call, None, &[]);
            assert!(
                matches!(&refused, Err(NativeError::UnknownValueUsed { call }) if *call == missing),
                "{refused:?}"
            );
            assert!(matches!(
                classify(refused.unwrap_err()),
                Failure::Refuse(NativeError::UnknownValueUsed { .. })
            ));
            ctx.call(scalar_call, None, &[])
        })
        .unwrap();
        assert_eq!(result, expected_scalar);
        assert_eq!(result, Value::Int(0));
        assert_eq!(host.unknown_host_calls(), control.unknown_host_calls());
        assert_eq!(host.unknown_host_call_count(), 2);
        host.set_strict_unknown_host_calls(true);
        assert!(
            matches!(with_host_context(&jar, &mut host, &routes, |ctx| ctx.call(call, None, &[])), Err(NativeError::UnknownHostCall(r)) if r == missing)
        );
        assert_eq!(host.unknown_host_call_count(), 3);
    }

    /// H2's placeholder redesign: `call_keeping_placeholder` answers the same counted
    /// reference call with the interpreter's own placeholder, naming the call, where
    /// `call` refuses it. It counts exactly what `call` and the interpreter count, and
    /// it still refuses a placeholder receiver before anything runs.
    #[test]
    fn keeping_a_placeholder_answers_it_and_counts_the_same() {
        let jar = NativeJar::default();
        let mut routes = Routes::default();
        let missing = MethodRef {
            owner: "example/Missing".into(),
            name: "lookup".into(),
            descriptor: "()Ljava/util/List;".into(),
        };
        let size = MethodRef {
            owner: "example/Missing".into(),
            name: "size".into(),
            descriptor: "()I".into(),
        };
        let call = routes.bind(Access::Static, missing.clone()).unwrap();
        let on_it = routes.bind(Access::Virtual, size).unwrap();
        let mut host = StdHost::new();
        let mut control = StdHost::new();
        let expected = jar
            .invoke_static_site_with_args(
                &missing.owner,
                &missing.name,
                &missing.descriptor,
                &[],
                &mut control,
            )
            .unwrap();
        assert_eq!(unknown_value_call(&expected).as_ref(), Some(&missing));
        let (kept, refused) = {
            let mut kept = None;
            let mut refused = None;
            with_host_context(&jar, &mut host, &routes, |ctx| {
                let value = ctx.call_keeping_placeholder(call, None, &[])?;
                refused = Some(ctx.call_keeping_placeholder(on_it, Some(&value), &[]));
                kept = Some(value);
                Ok(Value::Void)
            })
            .unwrap();
            (kept.unwrap(), refused.unwrap())
        };
        assert_eq!(kept, expected);
        assert!(
            matches!(&refused, Err(NativeError::UnknownValueUsed { call }) if *call == missing),
            "{refused:?}"
        );
        assert_eq!(host.unknown_host_calls(), control.unknown_host_calls());
        assert_eq!(host.unknown_host_call_count(), 1);
    }

    /// #705: every use of a counted placeholder is refused. A route's receiver is
    /// refused before either path runs, as `invoke*`/`getfield` refuse it, with
    /// nothing further counted and the error naming the producing call. An
    /// argument reaches a host model only on the general route, which decides.
    #[test]
    fn unknown_value_operands_are_refused_on_direct_and_general_routes() {
        let spec = "net/neoforged/neoforge/common/ModConfigSpec";
        let shape = format!("L{};", voxel_shape::VOXEL_SHAPE);
        let mut routes = Routes::default();
        let fast = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        let general = bind(&mut routes, Access::Virtual, spec, "isLoaded", "()Z");
        routes.entries[general.index as usize].fast = None;
        let field = bind(&mut routes, Access::GetField, spec, "loaded", "Z");
        let init = bind(&mut routes, Access::Constructor, spec, "<init>", "()V");
        let or_fast = bind(
            &mut routes,
            Access::Static,
            voxel_shape::SHAPES,
            "or",
            voxel_shape::OR_ARRAY_DESC,
        );
        let or_general = bind(
            &mut routes,
            Access::Static,
            voxel_shape::SHAPES,
            "or",
            voxel_shape::OR_ARRAY_DESC,
        );
        routes.entries[or_general.index as usize].fast = None;
        let source = MethodRef {
            owner: "example/Source".into(),
            name: "spec".into(),
            descriptor: format!("()L{spec};"),
        };
        let mut host = StdHost::new();
        with_host_context(&NativeJar::default(), &mut host, &routes, |ctx| {
            let unknown = ctx.runtime.host.unknown_host_call(&source)?;
            assert_eq!(unknown_value_call(&unknown).as_ref(), Some(&source));
            let counted = ctx.host().unknown_host_call_count();
            let refused = |result: Result<Value, NativeError>| {
                matches!(result, Err(NativeError::UnknownValueUsed { ref call }) if *call == source)
            };
            for route in [fast, general, field, init] {
                assert!(refused(ctx.call(route, Some(&unknown), &[])), "{route:?}");
            }
            assert_eq!(ctx.host().unknown_host_call_count(), counted);
            // `Shapes.or` with an unknown shape (first, or inside the array). The
            // interpreter's own helper holds no geometry for it, so it counts
            // `Shapes.or` and answers that call's unknown value instead of refusing
            // the operand. Either way nothing is answered. The direct route must do
            // exactly what the general route does: one count each, result refused.
            let or_call = MethodRef {
                owner: voxel_shape::SHAPES.into(),
                name: "or".into(),
                descriptor: voxel_shape::OR_ARRAY_DESC.into(),
            };
            let first = ctx.array(&format!("[{shape}"), vec![voxel_shape::block_shape()])?;
            let inner = ctx.array(&format!("[{shape}"), vec![unknown.clone()])?;
            for operands in [
                [unknown.clone(), first],
                [voxel_shape::block_shape(), inner],
            ] {
                for route in [or_fast, or_general] {
                    let before = ctx.host().unknown_host_call_count();
                    let result = ctx.call(route, None, &operands);
                    assert!(
                        matches!(&result, Err(NativeError::UnknownValueUsed { call }) if *call == or_call),
                        "{route:?}: {result:?}"
                    );
                    assert_eq!(ctx.host().unknown_host_call_count(), before + 1);
                }
            }
            assert_eq!(ctx.host().unknown_host_call_count(), counted + 4);
            Ok(Value::Void)
        })
        .unwrap();
    }

    /// #718: a direct model that counts must taint what the counted call could
    /// reach, exactly as the instruction does. `Shapes.or` over a shape with no
    /// geometry counts, so a list held in a static becomes uncertain on both
    /// routes, and both refuse the counted result (#705).
    #[test]
    fn counted_direct_model_taints_what_the_general_route_taints() {
        let shape = format!("L{};", voxel_shape::VOXEL_SHAPE);
        let or = MethodRef {
            owner: voxel_shape::SHAPES.into(),
            name: "or".into(),
            descriptor: voxel_shape::OR_ARRAY_DESC.into(),
        };
        let observe = |direct: bool| {
            let mut routes = Routes::default();
            let new_list = bind(
                &mut routes,
                Access::Constructor,
                "java/util/ArrayList",
                "<init>",
                "()V",
            );
            let union = routes.bind(Access::Static, or.clone()).unwrap();
            if !direct {
                routes.entries[union.index as usize].fast = None;
            }
            let mut host = StdHost::new();
            let mut observed = None;
            with_host_context(&NativeJar::default(), &mut host, &routes, |ctx| {
                let list = ctx.call(new_list, None, &[])?;
                let key = Runtime::<StdHost>::static_field_key(&MethodRef {
                    owner: "example/Holder".into(),
                    name: "list".into(),
                    descriptor: "Ljava/util/List;".into(),
                });
                Arc::make_mut(&mut ctx.runtime.static_fields).insert(key, list.clone());
                assert!(!ctx.runtime.collection_uncertain(&list));
                let unmodelled = Value::Host(HostRef::new(HostKind::VoxelShape, "unmodelled"));
                let rest = ctx.array(&format!("[{shape}"), vec![voxel_shape::block_shape()])?;
                let frame = ctx.runtime.next_frame_id;
                let result = ctx.call(union, None, &[unmodelled, rest]);
                assert!(
                    matches!(&result, Err(NativeError::UnknownValueUsed { call }) if *call == or),
                    "{result:?}"
                );
                // The direct route still answers without running a frame.
                assert_eq!(ctx.runtime.next_frame_id == frame, direct);
                observed = Some((
                    ctx.runtime.collection_uncertain(&list),
                    ctx.host().unknown_host_calls(),
                ));
                Ok(Value::Void)
            })
            .unwrap();
            observed.unwrap()
        };
        let general = observe(false);
        assert!(general.0, "the instruction taints the static list");
        assert_eq!(
            general.1,
            [(format!("{}#{}{}", or.owner, or.name, or.descriptor), 1)]
        );
        assert_eq!(observe(true), general);
    }
}
