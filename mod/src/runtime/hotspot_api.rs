//! The game/loader models behind a resolved shim member. A session borrows the
//! seeded host exclusively and keeps its interpreter heap live across native
//! calls. Class initialization, handle allocation, and counted answers all
//! belong to that same runtime. There is no JVM or JNI dependency here.

use super::*;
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
    site: ClassFile,
    fast: Option<DirectModel>,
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
        let (bytes, _) = jdk_call::build_site(
            &name,
            access.site(),
            &method.owner,
            &method.name,
            descriptor,
        )?;
        let site = ClassFile::parse(&bytes)?;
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
            site,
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
}

impl DirectModel {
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
            _ => None,
        }
    }
}

/// A live model session. Its runtime owns the fields, arrays, class state and
/// allocation counters for every call in the scope of [`with_host_context`].
pub struct HostContext<'call, 'host> {
    runtime: &'call mut Runtime<'host, StdHost>,
    routes: &'call Routes,
}

/// A movable, exclusively accessed session for a native bridge. Keep it under
/// the bridge lock and borrow a context for each JNI entry. The heap stays
/// loaded until the next tick boundary or explicit finish.
pub struct HostSession {
    // Drop order matters: destroy the borrower before releasing its backing.
    runtime: Option<Box<Runtime<'static, StdHost>>>,
    backing: BackingAllocation,
    routes: Arc<Routes>,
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
        }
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
        let result = self.store();
        self.open();
        result
    }

    /// Commit the last tick and recover the host for ordinary interpreter use.
    pub fn finish(mut self) -> Result<StdHost, NativeError> {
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
        action(&mut HostContext { runtime, routes })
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
        self.runtime.ensure_initialized(class)?;
        self.runtime.allocate_new(class)
    }

    /// Invoke a prebound member. A constructor accepts either an already
    /// allocated receiver or `None` for a fresh allocation of its owner.
    pub fn call(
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
        if let Some(fast) = route.fast
            && rt.classes.is_empty()
            && rt.linked.is_empty()
        {
            let answer = match (fast, receiver, args) {
                (DirectModel::ContentBuilder, None, []) => {
                    rt.content_builder_call(m, None, args)?
                }
                (DirectModel::StringCodec, None, [Value::Int(_)]) => {
                    stream_codec::static_call(m, args)
                }
                (DirectModel::EnumCodec, None, [Value::Host(h)])
                    if h.kind() == HostKind::Callback =>
                {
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
                _ => None,
            };
            if let Some(value) = answer {
                return Ok(value);
            }
        }
        let file = &route.site;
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

    #[test]
    fn unknown_results_and_strict_error_use_the_hosts_policy() {
        let jar = NativeJar::default();
        let mut routes = Routes::default();
        let missing = MethodRef {
            owner: "example/Missing".into(),
            name: "lookup".into(),
            descriptor: "()[I".into(),
        };
        let call = routes.bind(Access::Static, missing.clone()).unwrap();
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
        let result =
            with_host_context(&jar, &mut host, &routes, |ctx| ctx.call(call, None, &[])).unwrap();
        assert_eq!(result, expected);
        assert_eq!(host.unknown_host_calls(), control.unknown_host_calls());
        assert_eq!(host.unknown_host_call_count(), 1);
        host.set_strict_unknown_host_calls(true);
        assert!(
            matches!(with_host_context(&jar, &mut host, &routes, |ctx| ctx.call(call, None, &[])), Err(NativeError::UnknownHostCall(r)) if r == missing)
        );
        assert_eq!(host.unknown_host_call_count(), 2);
    }
}
