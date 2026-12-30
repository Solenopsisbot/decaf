//! NeoForge's mod-loading stages after the `@Mod` constructors: the lifecycle events FML and
//! NeoForge post to each mod's bus, in their order, with the event objects mods call into.
//!
//! # The order (`javap -c -p`, loader-12.0.12 and neoforge-26.3.0.101-universal)
//!
//! `ServerModLoader.load` (a client's `ClientModLoader` runs the same common steps) calls
//! `CommonModLoader.begin` and then `CommonModLoader.load`:
//!
//! | step | FML/NeoForge | event | here |
//! |---|---|---|---|
//! | Mod Construction | `ModLoader.constructMods`, per container `lambda$constructMods$0` | `FMLConstructModEvent`, after the constructors and `@EventBusSubscriber` injection | [`LoadingStage::Construct`] |
//! | Registry initialization | `CommonModLoader.lambda$begin$0`: `NewRegistryEvent`, `RegisterEvent` per registry | | not posted: counted |
//! | Config loading | `lambda$begin$1`: `ConfigTracker.loadConfigs` | `ModConfigEvent.Loading` | not posted: counted |
//! | | `NeoForge.EVENT_BUS.start()` | | |
//! | Common setup | `load` @8–18 | `FMLCommonSetupEvent` | [`LoadingStage::CommonSetup`] |
//! | Sided setup | `load` @21–48 | `FMLDedicatedServerSetupEvent` (`FMLClientSetupEvent` on a client) | [`LoadingStage::SidedSetup`] |
//! | Registration events | `RegistrationEvents.init` | `RegisterCapabilitiesEvent`, `RegisterTicketControllersEvent`, … | not posted: counted |
//! | Enqueue IMC | `load` @63–73 | `InterModEnqueueEvent` | [`LoadingStage::EnqueueImc`] |
//! | Process IMC | `load` @76–86 | `InterModProcessEvent` | [`LoadingStage::ProcessImc`] |
//! | Complete loading | `load` @89–118 | `FMLLoadCompleteEvent` | [`LoadingStage::LoadComplete`] |
//! | Network registry lock | `NetworkRegistry.setup` @16–23 | `RegisterPayloadHandlersEvent` | [`LoadingStage::NetworkSetup`] |
//!
//! Every `ParallelDispatchEvent` step is `ModLoader.dispatchParallelEvent`: one event per
//! container, posted with `ModContainer#acceptEvent` (the whole bus, `HIGHEST` to `LOWEST`), every
//! container in parallel, and then the step's `DeferredWorkQueue#runTasks` on the main thread.
//! `RegisterPayloadHandlersEvent` is `ModLoader.postEvent`: one shared event, phase by phase
//! (`EventPriority.values()`), each phase through every mod in `ModList` order.
//!
//! # The event objects
//!
//! An event is a host handle of its class and container (`host_game_event.rs`). The host answers
//! what the loader's classes answer:
//!
//! * `ModLifecycleEvent#getContainer`: the container the event was built for, the same
//!   container handle the `@Mod` constructor received (the event's key holds its mod id);
//! * `ParallelDispatchEvent#enqueueWork(Runnable|Supplier)`: `DeferredWorkQueue#enqueueWork`
//!   appends the work to the step's queue and answers its `CompletableFuture`. `runTasks` runs the
//!   queue in enqueue order once every container's event was posted; a task that throws is
//!   recorded (`captureException` suppresses it) and the rest still run, and the step then fails.
//!   The future is a marker whose every method is counted;
//! * `RegisterPayloadHandlersEvent#registrar` is the host's payload registrar: its `playTo*` /
//!   `configuration*` calls are recorded (`payload_registrations`, the probe's
//!   `payload_directions`). An embedding with no payload channel (the game's mod API at its pin)
//!   counts each one ([`StdHost::count_unrouted_payloads`]).
//!
//! Anything else a handler calls on an event (`getIMCStream`, …) goes on to the host and is counted
//! as an unknown host call, as every unmodelled call is; a jar whose handler leans on one is not
//! `ran-clean`.
//!
//! # What a registration path counts
//!
//! A listener on a class [`delivered`] names is accepted like a game event's: these classes are
//! posted here, or, for a client class on a dedicated server (and the dedicated-server setup on a
//! client), never posted by NeoForge on this side either. Every other mod-bus event (the registry,
//! config and registration events above) is still counted under its name.
//!
//! # Departures, named
//!
//! * **L1** a stage that fails (a listener or a deferred task threw) is recorded against the jar
//!   and the later stages still run. NeoForge stops loading there (`ModLoader.waitForFuture`
//!   @153–166: `cancelLoading`, `ModLoadingException`), as it stops on a failed constructor; the
//!   runtime's failures are its own limits more often than the jar's, as for an entrypoint.
//! * **L2** containers are posted one after another, in this jar's order, and jars in the game's
//!   load order; NeoForge posts them in parallel, so no order between mods is promised there.
//! * **L3** `RegisterPayloadHandlersEvent`'s phases run per jar: every phase of one jar's
//!   containers before the next jar's. The only state it shares across mods is the payload
//!   registry, which each jar's host keeps separately.
//! * **L4** the registry, config and registration events between the stages are not posted; a
//!   listener on one stays counted.

use crate::runtime::events::ListenerCallback;
use crate::runtime::neoforge_bus::BusListener;
use crate::runtime::{ExecutionBudget, MethodRef, NativeError, NativeJar, StdHost, Value};

const LIFECYCLE: &str = "net/neoforged/fml/event/lifecycle/";
const CONSTRUCT: &str = "net/neoforged/fml/event/lifecycle/FMLConstructModEvent";
const COMMON_SETUP: &str = "net/neoforged/fml/event/lifecycle/FMLCommonSetupEvent";
const SERVER_SETUP: &str = "net/neoforged/fml/event/lifecycle/FMLDedicatedServerSetupEvent";
const CLIENT_SETUP: &str = "net/neoforged/fml/event/lifecycle/FMLClientSetupEvent";
const ENQUEUE_IMC: &str = "net/neoforged/fml/event/lifecycle/InterModEnqueueEvent";
const PROCESS_IMC: &str = "net/neoforged/fml/event/lifecycle/InterModProcessEvent";
const LOAD_COMPLETE: &str = "net/neoforged/fml/event/lifecycle/FMLLoadCompleteEvent";
const PAYLOAD_HANDLERS: &str = "net/neoforged/neoforge/network/event/RegisterPayloadHandlersEvent";
const NEOFORGE_CLIENT: &str = "net/neoforged/neoforge/client/";

/// One step of NeoForge's loading after the constructors, in the order it runs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadingStage {
    Construct,
    CommonSetup,
    SidedSetup,
    EnqueueImc,
    ProcessImc,
    LoadComplete,
    NetworkSetup,
}

impl LoadingStage {
    /// Every stage, in NeoForge's order.
    pub const ALL: [LoadingStage; 7] = [
        LoadingStage::Construct,
        LoadingStage::CommonSetup,
        LoadingStage::SidedSetup,
        LoadingStage::EnqueueImc,
        LoadingStage::ProcessImc,
        LoadingStage::LoadComplete,
        LoadingStage::NetworkSetup,
    ];

    /// Apply registry binding before the first post following construction.
    pub fn begin(self, host: &mut StdHost) {
        if self != Self::Construct {
            host.holders_bound();
        }
    }

    /// The host handle for this event. Network setup shares one event across all containers.
    pub fn event_value(self, server: bool, id: &str) -> Value {
        crate::runtime::host_game_event::lifecycle_event(
            self.event(server),
            (self != Self::NetworkSetup).then_some(id),
        )
    }

    /// The step's name, as FML's progress bar and log name it.
    pub fn name(self) -> &'static str {
        match self {
            LoadingStage::Construct => "Mod Construction",
            LoadingStage::CommonSetup => "Common setup",
            LoadingStage::SidedSetup => "Sided setup",
            LoadingStage::EnqueueImc => "Enqueue IMC",
            LoadingStage::ProcessImc => "Process IMC",
            LoadingStage::LoadComplete => "Complete loading",
            LoadingStage::NetworkSetup => "Network registry lock",
        }
    }

    /// The event class this step posts on the side `server` names.
    pub fn event(self, server: bool) -> &'static str {
        match self {
            LoadingStage::Construct => CONSTRUCT,
            LoadingStage::CommonSetup => COMMON_SETUP,
            LoadingStage::SidedSetup if server => SERVER_SETUP,
            LoadingStage::SidedSetup => CLIENT_SETUP,
            LoadingStage::EnqueueImc => ENQUEUE_IMC,
            LoadingStage::ProcessImc => PROCESS_IMC,
            LoadingStage::LoadComplete => LOAD_COMPLETE,
            LoadingStage::NetworkSetup => PAYLOAD_HANDLERS,
        }
    }
}

/// Whether a NeoForge registration path accepts a listener on `class` without counting it: the game
/// fires it, a loading stage posts it on this side, or NeoForge never posts it on this side either.
pub(crate) fn delivered(class: &str, server: bool) -> bool {
    if crate::runtime::events::bus_event(class).is_some() {
        return true;
    }
    if LoadingStage::ALL
        .iter()
        .any(|stage| stage.event(server) == class)
    {
        return true;
    }
    if server {
        class == CLIENT_SETUP || class.starts_with(NEOFORGE_CLIENT)
    } else {
        class == SERVER_SETUP
    }
}

/// One piece of work `enqueueWork` queued.
#[derive(Clone, Debug, PartialEq)]
pub struct DeferredTask {
    /// The mod id of the container that queued it (`TaskInfo.owner`).
    pub container: String,
    /// The `Runnable` or `Supplier`.
    pub work: Value,
    pub supplier: bool,
    /// Monotonic 1-based serial matching the `HostKind::DeferredWork` handle key.
    pub serial: usize,
}

impl StdHost {
    /// Snapshot the stage's queue before invoking any tasks, as DeferredWorkQueue does.
    pub fn take_neoforge_deferred_work(&mut self) -> Vec<DeferredTask> {
        std::mem::take(&mut self.neoforge_bus.deferred)
    }

    /// Look up a currently queued deferred task by its monotonic per-host `serial`.
    pub fn neoforge_deferred_task(&self, serial: usize) -> Option<(Value, bool)> {
        self.neoforge_bus
            .deferred
            .iter()
            .find(|task| task.serial == serial)
            .map(|task| (task.work.clone(), task.supplier))
    }

    /// The lifecycle event objects' own methods; `None` leaves a call to the rest of the chain,
    /// which counts it.
    pub(crate) fn neoforge_lifecycle_instance(
        &mut self,
        r: &MethodRef,
        receiver: &Value,
        args: &[Value],
    ) -> Option<Result<Value, NativeError>> {
        let (class, container) = crate::runtime::host_game_event::lifecycle_parts(receiver)?;
        let container = container.unwrap_or_default();
        match (r.name.as_str(), r.descriptor.as_str()) {
            ("getContainer", "()Lnet/neoforged/fml/ModContainer;") if !container.is_empty() => {
                Some(Ok(self.neoforge_container(&container)))
            }
            (
                "enqueueWork",
                "(Ljava/lang/Runnable;)Ljava/util/concurrent/CompletableFuture;"
                | "(Ljava/util/function/Supplier;)Ljava/util/concurrent/CompletableFuture;",
            ) if class.starts_with(LIFECYCLE) && !container.is_empty() => {
                let work = args.first()?.clone();
                // Real NeoForge `DeferredWorkQueue#enqueueWork` calls
                // `CompletableFuture.runAsync(work, ...)` / `supplyAsync(work, ...)`, which
                // throws `NullPointerException` synchronously when `work == null`.
                if matches!(work, Value::Ref(None)) {
                    return Some(Err(NativeError::UncaughtException {
                        class: "java/lang/NullPointerException".into(),
                        message: None,
                        frame: None,
                    }));
                }
                self.neoforge_bus.deferred_serial += 1;
                let serial = self.neoforge_bus.deferred_serial;
                self.neoforge_bus.deferred.push(DeferredTask {
                    container,
                    work,
                    supplier: r.descriptor.contains("Supplier"),
                    serial,
                });
                Some(Ok(crate::runtime::host_events::deferred_work(serial)))
            }
            _ => None,
        }
    }
}

/// [`StdHost::count_unrouted_payloads`]: one unknown host call per recorded payload registration,
/// named `PayloadRegistrar#<direction> (<why>)`.
pub(crate) fn count_unrouted_payloads(host: &mut StdHost, why: &str) {
    for registration in &host.payload_registrations {
        host.unknown_host_calls.record_tainting(format!(
            "net/neoforged/neoforge/network/registration/PayloadRegistrar#{} ({why})",
            registration.direction
        ));
    }
}

impl NativeJar {
    /// Posts `stage`'s event to this jar's containers. Answers one line per post a listener ended
    /// by throwing (that container's post stops there, as `EventBus#post` rethrows).
    pub fn run_loading_stage(
        &self,
        stage: LoadingStage,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Vec<String> {
        // Every `RegisterEvent` fires between construction and common setup: from here on a
        // holder is bound (`host_registry::Binding`).
        stage.begin(host);
        let server = host.environment_type == "SERVER";
        let class = stage.event(server);
        let containers = self.neoforge_container_ids();
        let mut failures = Vec::new();
        if stage == LoadingStage::NetworkSetup {
            // `ModLoader.postEvent`: one event, phase by phase, every container within a phase.
            let event = stage.event_value(server, "");
            for priority in 0..5u8 {
                for id in &containers {
                    let listeners = self.posted_listeners(host, class, id, Some(priority));
                    if let Err(failure) = self.post(stage, id, &listeners, &event, host, budget) {
                        failures.push(failure);
                        return failures;
                    }
                }
            }
            return failures;
        }
        for id in &containers {
            let event = stage.event_value(server, id);
            let listeners = self.posted_listeners(host, class, id, None);
            if let Err(failure) = self.post(stage, id, &listeners, &event, host, budget) {
                failures.push(failure);
            }
        }
        failures
    }

    /// The listeners container `id`'s bus holds for `class` (of one priority, or all), in the
    /// order its `post` runs them: priority, then registration. Taken before the post runs: a
    /// listener added while it runs is not part of it.
    pub fn posted_listeners(
        &self,
        host: &StdHost,
        class: &str,
        id: &str,
        priority: Option<u8>,
    ) -> Vec<BusListener> {
        let bus = crate::runtime::neoforge_bus::mod_bus(Some(id));
        let mut listeners: Vec<BusListener> = host
            .neoforge_bus
            .listeners
            .iter()
            .filter(|listener| {
                listener.class == class
                    && listener.bus == bus
                    && priority.is_none_or(|priority| listener.priority == priority)
            })
            .cloned()
            .collect();
        listeners.sort_by_key(|listener| listener.priority);
        listeners
    }

    /// Runs `listeners` with `event`; the first that throws ends the post.
    fn post(
        &self,
        stage: LoadingStage,
        id: &str,
        listeners: &[BusListener],
        event: &Value,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<(), String> {
        // `dispatchParallelTask` posts with the container active; `postEvent` sets none.
        let active = (stage != LoadingStage::NetworkSetup).then_some(id);
        let previous = crate::runtime::neoforge_imc::set_active(host, active);
        let posted = self.post_listeners(stage, id, listeners, event, host, budget);
        crate::runtime::neoforge_imc::set_active(host, previous.as_deref());
        posted
    }

    fn post_listeners(
        &self,
        stage: LoadingStage,
        id: &str,
        listeners: &[BusListener],
        event: &Value,
        host: &mut StdHost,
        budget: &ExecutionBudget,
    ) -> Result<(), String> {
        for listener in listeners {
            if let Err(error) =
                self.invoke_listener_callback(&listener.callback, vec![event.clone()], host, budget)
            {
                let target = match &listener.callback {
                    ListenerCallback::Indy { target, .. } => target,
                    ListenerCallback::Object { method, .. }
                    | ListenerCallback::Static { method } => method,
                };
                return Err(format!(
                    "{}: {id}: {} listener {}#{}: {error}",
                    stage.name(),
                    listener.class.rsplit('/').next().unwrap_or(&listener.class),
                    target.owner,
                    target.name
                ));
            }
        }
        Ok(())
    }

    /// `DeferredWorkQueue#runTasks`: every task this jar's containers queued, in FIFO order
    /// (including tasks enqueued from inside running deferred work, matching
    /// `ConcurrentLinkedDeque.forEach`). Answers one line per task that threw; the rest still run.
    pub fn run_deferred_work(&self, host: &mut StdHost, budget: &ExecutionBudget) -> Vec<String> {
        let mut failures = Vec::new();
        for _ in 0..10_000 {
            let tasks = host.take_neoforge_deferred_work();
            if tasks.is_empty() {
                break;
            }
            for task in tasks {
                let Some(callback) = self.deferred_callback(host, &task) else {
                    continue;
                };
                let container = &task.container;
                // `DeferredWorkQueue.lambda$makeRunnable$0` runs a task with its owner active.
                let previous = crate::runtime::neoforge_imc::set_active(host, Some(container));
                let ran = self.invoke_listener_callback(&callback, Vec::new(), host, budget);
                crate::runtime::neoforge_imc::set_active(host, previous.as_deref());
                if let Err(error) = ran {
                    failures.push(format!("deferred work of {container}: {error}"));
                }
            }
        }
        failures
    }

    /// Resolve a queued task and account for one whose callback Decaf cannot run.
    pub fn deferred_callback(
        &self,
        host: &mut StdHost,
        task: &DeferredTask,
    ) -> Option<ListenerCallback> {
        let callback = self.work_callback(task);
        if callback.is_none() {
            // A `Runnable` the runtime cannot run: counted, never skipped silently.
            let kind = if task.supplier {
                "Supplier"
            } else {
                "Runnable"
            };
            host.unknown_host_calls.record_tainting(format!(
                "net/neoforged/fml/DeferredWorkQueue#runTasks()V (a {kind} the runtime cannot run)"
            ));
        }
        callback
    }

    /// How a queued `Runnable#run` or `Supplier#get` is reached: a lambda or method reference, or
    /// a jar object's method.
    fn work_callback(&self, task: &DeferredTask) -> Option<ListenerCallback> {
        if let Some(marker) = crate::runtime::callback_marker::lambda_of(&task.work) {
            return Some(ListenerCallback::Indy {
                target: marker.target,
                captures: marker.captures,
            });
        }
        let class = crate::runtime::jar_object::object_class(&task.work)?;
        let (name, descriptor) = if task.supplier {
            ("get", "()Ljava/lang/Object;")
        } else {
            ("run", "()V")
        };
        let method = crate::runtime::events::resolve_method(self, class, name, descriptor)?;
        Some(ListenerCallback::Object {
            receiver: task.work.clone(),
            method,
        })
    }
}

#[cfg(test)]
#[path = "neoforge_lifecycle_tests.rs"]
pub(crate) mod tests;
