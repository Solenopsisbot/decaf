use super::{fabric, real};
use crate::{
    Args, bridge, crossings, extract_nested, facts,
    game_init_trace::{self, Phase},
    java_error, jstrings, ms, rss, sandbox, tick_bench,
};
use decaf_hotspot::vm::Vm;
use jni::objects::JValue;
use serde_json::json;
use std::{path::PathBuf, time::Instant};

/// Sample the active JVM namespace. The process trace can refer to a different
/// interpreter run, including one whose file effects were rolled back.
fn file_epoch(state: &mut bridge::State) -> serde_json::Value {
    // A worker wrote these with no order before dispatch: what they hold here depends on
    // timing, so no digest, size or entry count is reported for them.
    let unordered = state.unordered_files();
    let below = |folder: &str| {
        unordered.iter().any(|path| {
            path.strip_prefix(folder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    };
    let context = state.backend.model_context();
    let (unknown, cause) = context.file_epoch();
    let mut result = json!({
        "root_unknown": unknown,
        "cause": cause.map(|(call, tier)| json!({
            "member": format!("{}#{}{}", call.owner, call.name, call.descriptor),
            "operand_tier": format!("{tier:?}"),
        })),
    });
    let mut snapshots = context.session_config_snapshot().peekable();
    if snapshots.peek().is_some() {
        use sha2::{Digest, Sha256};
        result["session_files"] = json!(
            snapshots
                .map(|(path, bytes)| {
                    if below(path) {
                        return json!({
                            "path": path, "bytes": null, "sha256": null, "unordered": true,
                        });
                    }
                    json!({
                        "path": path,
                        "bytes": bytes.map(<[u8]>::len),
                        "sha256": bytes.map(|b| format!("{:x}", Sha256::digest(b))),
                    })
                })
                .collect::<Vec<_>>()
        );
    }
    let mut folders = context.session_folder_snapshot().peekable();
    if folders.peek().is_some() {
        result["session_folders"] = json!(
            folders
                .map(|(path, state)| {
                    if below(path) {
                        return json!({
                            "path": path, "known": false, "exists": null, "entries": null,
                            "unordered": true,
                        });
                    }
                    json!({
                        "path": path,
                        "known": state.is_some(),
                        "exists": state.map(|names| names.is_some()),
                        "entries": state.flatten(),
                    })
                })
                .collect::<Vec<_>>()
        );
    }
    result
}

/// w1220 P5 stage 1.3: the report's `fabric_epoch_ladder`. Slots are `bootstrap` (the bootstrap
/// pass) and `checks` (the entrypoint checks' config plugins), both from `fabric.rs`, then
/// `open`, the entrypoint index (as in `entrypoint_results`) and `end` (after the last
/// entrypoint).
fn epoch_ladder_json(
    ladder: Option<horizon_native_java::epoch_ladder::Ladder>,
) -> serde_json::Value {
    use horizon_native_java::epoch_ladder::{ROWS, Row, TRANSITIONS};
    let Some(ladder) = ladder else {
        return serde_json::Value::Null;
    };
    let row = |row: &Row| {
        json!({"seq": row.seq, "slot": row.slot, "member": row.member, "tier": row.tier,
            "already_unknown": row.already})
    };
    let causes = ladder.causes.as_ref().map(causes_json);
    let mut report = json!({
        "first_transition": ladder.transitions.first().map(row),
        "transitions": ladder.transitions.iter().map(row).collect::<Vec<_>>(),
        "transitions_kept": TRANSITIONS,
        "attempts": ladder.next,
        "rows": ladder.rows.iter().map(row).collect::<Vec<_>>(),
        "rows_kept": ROWS,
        "by_slot": ladder.by_slot.iter().map(|(slot, members)| json!({
            "slot": slot,
            "members": members.iter().map(|(member, n)| json!({"member": member, "attempts": n}))
                .collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    if let Some(causes) = causes {
        report["causes"] = causes;
    }
    report
}

/// The ladder's `causes`: every distinct reason the files are unknown, hidden ones included.
fn causes_json(causes: &horizon_native_java::epoch_ladder::Causes) -> serde_json::Value {
    use horizon_native_java::epoch_ladder::{CAUSES, DETAILED_CAUSES, SITES, Site};
    json!({
        "counted_reads": causes.counted_reads.iter().map(|read| json!({
            "slot": read.slot,
            "stage": read.stage,
            "member": read.member,
            "path": read.path,
            "worker": read.worker,
            "discarded": read.slot == "checks",
        })).collect::<Vec<_>>(),
        "reads_dropped": causes.reads_dropped,
        "read_limit": horizon_native_java::epoch_ladder::READ_LIMIT,
        "rows": causes.kept.iter().map(|cause| json!({
            "seq": cause.seq,
            "slot": cause.slot,
            "stage": cause.stage,
            "source": cause.source.text(),
            "member": cause.member,
            "tier": cause.tier,
            "already_unknown": cause.already,
            "paths": cause.paths,
            "worker": cause.worker,
            // The entrypoint checks' file changes are put back before the JVM runs.
            "discarded": cause.slot == "checks",
            "site": match &cause.site {
                Site::Frames(frames) => json!(frames),
                Site::None | Site::Limit => serde_json::Value::Null,
            },
            "site_limit": cause.site == Site::Limit,
            "attempts": cause.attempts,
        })).collect::<Vec<_>>(),
        "rows_kept": CAUSES,
        "sites_read_per_member": SITES,
        "rows_with_site_budget": DETAILED_CAUSES,
        "attempts": causes.noted,
        "attempts_dropped": causes.dropped,
        "unnamed_fast_calls": causes.unnamed_fast_calls,
    })
}

/// The report's `fabric_entity_factory_refusals` (`bridge/entity_refusals.rs`), in the ladder's
/// slots. Null when nothing recorded.
fn entity_refusals_json(refusals: Option<bridge::entity_refusals::Refusals>) -> serde_json::Value {
    let Some(refusals) = refusals else {
        return serde_json::Value::Null;
    };
    json!({
        "refused": refusals.refused,
        "rows": refusals.rows.iter().map(|row| json!({
            "seq": row.seq,
            "slot": row.slot,
            "member": row.member,
            "check": row.check,
            "owner": row.owner,
            "touched": row.touched.iter().map(|companion| json!({
                "owner": companion.owner,
                "known": companion.known,
                "targeted": companion.targeted,
                "mixins": companion.mixins,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "rows_kept": bridge::entity_refusals::ROWS,
    })
}

/// The report's `fabric_entity_build_refusals`: the same for `EntityType$Builder.build`. A row's
/// `blockers` is an index into `blocker_sets`. Null when nothing recorded.
fn entity_builds_json(refusals: Option<&bridge::entity_refusals::Refusals>) -> serde_json::Value {
    let Some(refusals) = refusals else {
        return serde_json::Value::Null;
    };
    let builds = &refusals.builds;
    json!({
        "refused": builds.refused,
        "rows": builds.rows.iter().map(|row| json!({
            "seq": row.seq,
            "slot": row.slot,
            "member": row.member,
            "check": row.check,
            "owner": row.owner,
            "blockers": row.blockers,
            "call": row.call,
            "unchecked": row.unchecked,
        })).collect::<Vec<_>>(),
        "blocker_sets": builds.sets.iter().map(|set| set.iter().map(|blocker| json!({
            "owner": blocker.owner,
            "checks": blocker.checks,
            "mixins": blocker.mixins.as_ref().map(|(names, _)| names),
            "exact": blocker.mixins.as_ref().is_some_and(|(_, exact)| *exact),
        })).collect::<Vec<_>>()).collect::<Vec<_>>(),
        "rows_kept": bridge::entity_refusals::ROWS,
    })
}

/// The report's `fabric_registry_attempts` (horizon-native-java `registry_attempts.rs`), in the
/// ladder's slots. Null when nothing recorded.
fn registry_attempts_json(
    attempts: Option<&horizon_native_java::registry_attempts::RegistryAttempts>,
) -> serde_json::Value {
    use horizon_native_java::registry_attempts::{Operand, ROWS, Status};
    let Some(attempts) = attempts else {
        return serde_json::Value::Null;
    };
    let operand = |operand: &Operand| match operand {
        Operand::Registry(id) => json!({"registry": id}),
        Operand::Id(id) => json!({"id": id}),
        Operand::Key { registry, id } => json!({"key": {"registry": registry, "id": id}}),
        Operand::Placeholder(member) => json!({"placeholder": member}),
        Operand::Null => json!({"null": true}),
        Operand::Unnamed(kind) => json!({"unnamed": kind}),
        Operand::TooLong => json!({"too_long": true}),
    };
    json!({
        "attempts": attempts.attempts(),
        "counted": attempts.counted,
        "refused": attempts.refused,
        "threw": attempts.threw,
        "rows": attempts.rows.iter().map(|row| json!({
            "seq": row.seq,
            "slot": row.slot,
            "member": row.member,
            "status": match row.status {
                Status::Counted => "counted",
                Status::Refused => "refused",
                Status::Threw => "threw",
            },
            "host_total": row.host_total,
            "rewound": row.rewound,
            // Both null when no returning call explained the count.
            "registry": row.operands.as_ref().map(|named| operand(&named.registry)),
            "ids": row.operands.as_ref()
                .map(|named| named.ids.iter().map(operand).collect::<Vec<_>>()),
        })).collect::<Vec<_>>(),
        "rows_kept": ROWS,
    })
}

/// Name the slot of every `--fabric-epoch-ladder` diagnostic.
fn diagnostic_slot(label: &str) {
    horizon_native_java::epoch_ladder::slot(label);
    let _ = bridge::try_with(|s| {
        s.backend.host().registry_attempts_slot(label);
        if let Some(refusals) = &mut s.entity_refusals {
            refusals.slot(label);
        }
        s.vec3_trace_slot(label);
    });
}

/// M1: what the host's own Mixin index follows (`Counted.decided`), for the report: how many of the
/// launch's selection rows it holds and knows, whether the launch is globally uncertain, any
/// target-level uncertain classes, and the selection of each class asked for (`--mixin-selection`;
/// `"*"` dumps every class in `by_target`). Null when the launch handed none over (or cleared it).
fn host_index(state: &mut bridge::State, classes: &[String]) -> serde_json::Value {
    let context = state.model_context();
    let Some(selection) = context.launch_mixin_selection() else {
        return serde_json::Value::Null;
    };
    let (mixins, known) = context.launch_mixin_decision_counts().unwrap_or((0, 0));
    let mut index = json!({
        "mixins": mixins,
        "known": known,
        "all_uncertain": selection.all_uncertain,
        "uncertain_targets": selection
            .uncertain_targets
            .iter()
            .map(|t| t.replace('/', "."))
            .collect::<Vec<_>>(),
    });
    let dump_all = classes.iter().any(|c| c == "*");
    if dump_all {
        let mut map = serde_json::Map::new();
        for target in selection.by_target.keys() {
            let sel = selection.for_class(target);
            let rows: Vec<_> = sel
                .mixins
                .iter()
                .map(|mixin| json!([mixin.name.replace('/', "."), mixin.certain]))
                .collect();
            map.insert(
                target.replace('/', "."),
                json!({"certain": sel.certain, "complete": sel.complete, "mixins": rows}),
            );
        }
        index["selection"] = serde_json::Value::Object(map);
    }
    for class in classes {
        if class == "*" {
            continue;
        }
        let sel = selection.for_class(&class.replace('.', "/"));
        let rows: Vec<_> = sel
            .mixins
            .iter()
            .map(|mixin| json!([mixin.name.replace('/', "."), mixin.certain]))
            .collect();
        index["selection"][class.as_str()] = json!({
            "certain": sel.certain,
            "complete": sel.complete,
            "mixins": rows,
        });
    }
    index
}

/// The declared launch's checks before and after opening: the temporary directory's identity
/// (`NettyTemp.verify`) and every input `recorded` right after the JVM was created
/// (`declared_launch.rs`), unchanged. A `client` compares its own snapshot and declares no heap.
fn verify_tmpdir(
    env: &mut jni::JNIEnv,
    recorded: Option<&serde_json::Value>,
    client: bool,
) -> Result<(), String> {
    let valid = env
        .call_static_method("decaf/rt/sandbox/NettyTemp", "verify", "()Z", &[])
        .and_then(|v| v.z())
        .map_err(|_| crate::java_error(env))?;
    if !valid {
        return Err("refused: --fabric-tmpdir launch inputs or directory identity differ".into());
    }
    if recorded != Some(&crate::declared_launch::snapshot(env, client)?) {
        return Err("refused: declared launch (--fabric-tmpdir /tmp) inputs changed".into());
    }
    if client {
        return Ok(());
    }
    // M1: from here `Runtime.maxMemory()` answers a mod with the recorded value.
    let heap: i64 = recorded
        .and_then(|inputs| inputs["runtime:maxMemory"].as_str()?.parse().ok())
        .ok_or("declared launch: no recorded Runtime.maxMemory")?;
    env.call_static_method(
        "decaf/rt/sandbox/DeclaredLaunch",
        "declareHeap",
        "(J)V",
        &[heap.into()],
    )
    .map_err(|_| crate::java_error(env))?;
    Ok(())
}

pub(crate) fn run<'vm>(
    args: &Args,
    owner: &'vm mut Option<Vm>,
    command_attachment: &mut Option<crate::vm::ThreadAttachment<'vm>>,
    game_overlay: &mut Option<tempfile::TempDir>,
) -> Result<serde_json::Value, String> {
    let t_all = Instant::now();
    let rss_start = rss();
    // lazyjars: the refusal counter is process-wide; this launch reports its own.
    let jar_refusals_start = horizon_native_java::jar_source_refusals();
    let path = PathBuf::from(args.jars.first().ok_or("no jar")?);
    let server = !fabric::stages(&args.kind).0;
    if args.facts_json && args.kind == "decaf" {
        return crate::parity::warm(args, None);
    }
    // The shim surface first (r21 review F5): on a stale Fabric or Servux release nothing of
    // the pack is selected, opened or run, and no VM is created, as on NeoForge.
    if let Some(release) = facts::stale_release_at(&args.facts) {
        let reason = facts::stale_surface_reason(release);
        if args.facts_json {
            return Ok(json!({"schema_version":2, "verdict":"refused",
                "stage":facts::STALE_SURFACE_STAGE, "reason":reason, "nested_entrypoints":false,
                "phases":[],"registrations":[],"counted_calls":{},"events":{"events":{},"unsupported":{}},
                "timings_ms":{"wall":ms(t_all)},"peak_rss_kib":rss().1}));
        }
        return Err(format!("refused: {reason}"));
    }

    // 1. The real Fabric Loader 0.20.1 selects the mods (`loader::real`), before any mod code:
    // in the launch's own JVM, created first for it, or, for `DECAF_RESOLVE_ONLY` (no JVM), in
    // a `java` process of its own running the same class.
    let side = fabric::side(&args.kind);
    let t = Instant::now();
    let (selection, vm) = if std::env::var_os("DECAF_RESOLVE_ONLY").is_some() {
        let selection =
            real::select_in_process(real::Program::ClassPath(&args.cp), &args.jars, side);
        (selection, None)
    } else {
        let rss_before_vm = rss();
        let (vm, create_ms) = super::create_fabric_vm(
            owner,
            &args.cp,
            game_overlay,
            args.fabric_config.declared_tmpdir,
        )?;
        let rss_after_vm = rss();
        // w1220 P5 stage 1.1: the declared launch's inputs, asserted before the real Fabric
        // Loader selects anything and recorded for the report and the cache key.
        if args.fabric_config.declared_tmpdir {
            let inputs = crate::attached(vm, |env| {
                let client = args.fabric_config.production_client;
                let inputs = crate::declared_launch::snapshot(env, client)?;
                crate::declared_launch::check(&inputs, crate::declared_launch::options())?;
                if client {
                    crate::declared_launch::check_client(&inputs)?;
                }
                Ok(inputs)
            })?;
            let _ = args.fabric_config.launch.set(inputs);
        }
        // A missing or unpinned loader jar refuses the launch like Fabric's own refusal; a
        // failed attach or detach is an error of the run. `select_in_vm` checks the pins as it
        // copies the jars, so the value is read and hashed once.
        let selection = match real::class_path_value() {
            Ok(cp) => crate::attached(vm, |env| {
                let selected = real::select_in_vm(env, &cp, &args.jars, side);
                if selected.is_ok() {
                    super::reserve_game_access(env, game_overlay.as_ref())?;
                }
                Ok(selected)
            })?,
            Err(e) => Err(fabric::Refusal::at("resolve", e)),
        };
        (
            selection,
            Some((vm, rss_before_vm, create_ms, rss_after_vm)),
        )
    };
    let select_ms = ms(t);

    // 2. Decaf's own reading of the jars Fabric selected: metadata, entrypoints, and the host
    // seeded with them (resources, mod list), exactly as `horizon-native-java`'s probe does.
    let t = Instant::now();
    let facts = facts::Facts::read(&args.facts);
    // NeoForge runs go through `loader::neoforge::run`; this path is Fabric only.
    let (jar, host, mut fabric, bootstrap) = {
        let game_classes: Vec<&str> = facts
            .as_ref()
            .map(facts::Facts::minecraft_classes)
            .unwrap_or_default();
        let loader_exact = facts
            .as_ref()
            .is_ok_and(super::exact::loader_exact_shims_present);
        let game_jar = facts
            .as_ref()
            .ok()
            .and_then(super::builtin_roots::server_game_jar);
        // `--facts-json`'s bootstrap phase reads the jar's listeners, which can parse a
        // dropped class again (lazyparse). That read is resolve's: a jar that changed on disk
        // by now refuses the launch at `load`, as it does during resolve.
        let prepared = selection
            .and_then(|selection| {
                fabric::prepare_staged(
                    &args.jars,
                    &args.kind,
                    &game_classes,
                    loader_exact,
                    game_jar,
                    selection,
                    &args.fabric_config,
                )
            })
            .and_then(|(jar, host, plan)| {
                let bootstrap = if args.facts_json {
                    Some(fabric::refuse_changed_jar(|| {
                        Ok(json!({"stage": "bootstrap_mixins", "failures": plan.bootstrap_failures,
                               "registrations": horizon_native_java::verdict::registration_facts(&host),
                               "events": horizon_native_java::verdict::event_facts(&host, &jar, server)}))
                    })?)
                } else {
                    None
                };
                Ok((jar, host, plan, bootstrap))
            });
        match prepared {
            Ok((jar, host, plan, bootstrap)) => (jar, host, Some(plan), bootstrap),
            Err(refusal) => {
                let (stage, error) = (refusal.stage, refusal.reason);
                if args.facts_json {
                    // `stage` and `reason` name the rule that refused the launch. A report
                    // with no phases must not read as "no entrypoint": a missing dependency
                    // stops Fabric before any entrypoint is discovered (docs/hotspot/fabric.md).
                    return Ok(
                        json!({"schema_version":2, "verdict":"refused","stage":stage,"reason":error,
                        "nested_entrypoints":false,
                        "phases":[],"registrations":[],"counted_calls":{},"events":{"events":{},"unsupported":{}},
                        "timings_ms":{"wall":ms(t_all)},"peak_rss_kib":rss().1}),
                    );
                }
                return Ok(json!({
                    "status": "error", "runtime": "hotspot", "stage": stage, "error": error,
                    "verdict": "refused", "entrypoints": [], "registrations": [], "nested_entrypoints": false,
                    "unknown_host_call_count": 0, "unknown_host_calls": [], "bridge_refusals": [],
                }));
            }
        }
    };
    // Scale-2: resolve dropped the providers it parsed and left the linked classes dormant.
    // Their constant-pool text is only in the interner's table now: release it, then give the
    // freed pages back.
    horizon_native_java::release_unused_pool_text();
    crate::scale::trim_malloc();
    let mut entrypoints = std::mem::take(&mut fabric.as_mut().expect("fabric plan").entries);
    let seed_ms = ms(t);
    // H9/scale-2: `DECAF_RESOLVE_ONLY=1` stops here, with the resolved jar, host and plan still
    // alive, so a heap profiler run on the process sees what resolve leaves resident. No JVM
    // is created.
    if std::env::var_os("DECAF_RESOLVE_ONLY").is_some() {
        if let Ok(ref read) = facts {
            read.verify_integrity()?;
        }
        let plan = fabric.as_ref().expect("fabric plan");
        let mut report = json!({"status": "resolved", "entrypoints": entrypoints.len(),
            "entry_failures": plan.entry_failures.len(), "seed_ms": seed_ms, "real_select_ms": select_ms,
            "resolve_steps": plan.steps.json(), "rss_kib": rss().0, "hwm_kib": rss().1,
            "dormant": plan.dormant, "revived": horizon_native_java::linked_class_revivals(),
            "reparsed": horizon_native_java::jar_class_reparses(),
            "reparse_trace": horizon_native_java::jar_class_reparse_trace(),
            "jar_source_refusals": horizon_native_java::jar_source_refusals() - jar_refusals_start,
            "malloc_bytes": crate::scale::malloc_in_use(),
            "memory": std::env::var_os("DECAF_RESOLVE_SMAPS").map(|_| crate::scale::memory_breakdown())});
        args.fabric_config.annotate(&mut report);
        // realpack-r6: the report goes where every other report goes. `driver` has already
        // created `--report-file` (empty), and this path exits without returning to it.
        match &args.report_file {
            Some(path) => std::fs::write(path, format!("{report}\n"))
                .map_err(|e| format!("writing report {}: {e}", path.display()))?,
            None => println!("{report}"),
        }
        if let Some(path) = std::env::var_os("DECAF_RESOLVE_DECISIONS") {
            // The host's own counts so far (bootstrap, checks) and the plan, for diffing.
            let mut decisions = plan.decisions_json();
            args.fabric_config.annotate(&mut decisions);
            decisions["host_counted"] = json!(host.unknown_host_call_count());
            decisions["host_calls"] = json!(format!("{:?}", host.unknown_host_calls()));
            decisions["registrations"] =
                json!(horizon_native_java::verdict::registration_facts(&host));
            let _ = std::fs::write(
                path,
                serde_json::to_string_pretty(&decisions).unwrap_or_default(),
            );
        }
        std::process::exit(0);
    }
    // Match `ticks`: the resolver verified the minecraft builtin. Seed the game-side
    // WorldVersion after interpreter bootstrap and before opening the bridge.
    let host = host.with_game_version(real::MINECRAFT);
    // The bridge takes the jar by shared reference.
    let jar = std::sync::Arc::new(jar);
    let facts = facts?;
    if args.fabric_config.game_effects.is_some() && !facts.pinned_fabric_surface() {
        return Err("--fabric-game-file-effects requires the pinned Fabric 26.3 facts".into());
    }

    // 3. The natives, the mod class loader, on the JVM step 1 created.
    let (vm, rss_before_vm, create_ms, rss_after_vm) = vm.ok_or("no JVM")?;
    // Keep this guard in the dispatcher across every return, including
    // errors, so the CLI can publish before a potentially blocked detach.
    let attachment = command_attachment.insert(vm.attach().map_err(|e| e.to_string())?);
    // SAFETY: JNI references stay inside this command and the dispatcher owns the VM.
    let mut env = unsafe { attachment.raw_env() };
    // H6's natives. The bridge registers its own when the session opens.
    sandbox::register(&mut env)?;
    crate::scale::bridge_prof::reset();
    // One bridge session for the whole load: the natives, the state and its teardown.
    let mut session_id = 0u64;
    let mut report = bridge::scope(&mut env, |env| -> Result<serde_json::Value, String> {
        let t_bridge = Instant::now();
        let _session = bridge::try_install(bridge::State::try_new(host, facts)?)?.single_launch();
        session_id = bridge::active_session_id();
        let bridge_init_ms = ms(t_bridge);

        let t = Instant::now();
        let (mut open_ms, mut rss_after_open) = (0.0, (0, 0));
        let nested_dir = std::env::temp_dir().join(format!("decaf-hotspot-{}", std::process::id()));
        let jfacts = env.new_string(&args.facts).map_err(|e| e.to_string())?;
        let mut fabric_boot = None;
        // What Mixins merge into the game's bootstrap, counted once Mixin has selected.
        let mut bootstrap_members = None;
        if let Some(plan) = &mut fabric {
            // Restrict the refusal window to this open on the dispatch thread.
            // Missing diagnostics must never become an additional launch failure.
            let dispatch = bridge::current_exec_context();
            let prior_failures = plan.bootstrap_failures.len();
            let before = if args.facts_json {
                None
            } else {
                bridge::try_with(|s| (s.context_refusal_count(dispatch), file_epoch(s))).ok()
            };
            // H7: opening also records a failed Mixin selection as a bootstrap failure.
            let client = args.fabric_config.production_client;
            if args.fabric_config.declared_tmpdir {
                verify_tmpdir(env, args.fabric_config.launch.get(), client)?;
            }
            if client {
                // The embedded client never calls this, so it keeps its own Netty counts.
                env.call_static_method(
                    "decaf/rt/sandbox/NettyTemp",
                    "standaloneClient",
                    "()V",
                    &[],
                )
                .map_err(|_| crate::java_error(env))?;
            }
            if args.fabric_config.epoch_ladder {
                horizon_native_java::epoch_ladder::continue_at("open");
                horizon_native_java::epoch_ladder::stage("loader open and Mixin selection");
                // A session that cannot record leaves the field null and the launch as it was.
                let _ = bridge::try_with(|s| {
                    s.entity_refusals = Some(bridge::entity_refusals::Refusals::at("open"));
                    s.backend.host().record_registry_attempts("open");
                });
                bridge::vec3_trace::start(env);
                game_init_trace::start(bridge::active_facts());
                crate::first_touch::start(env, "before open");
                game_init_trace::stage(env, Phase::Open, "before open");
            }
            bridge::bootstrap_hold::configure_launch_classpath(&args.cp);
            bridge::try_with(|s| s.begin_bootstrap_hold()).map_err(|e| format!("{e:?}"))?;
            game_init_trace::begin_exact_watch(env, bridge::active_facts());
            let opened = plan.open(env, &jfacts).and_then(|()| {
                game_init_trace::finish_open_watch(env);
                if args.fabric_config.declared_tmpdir {
                    verify_tmpdir(env, args.fabric_config.launch.get(), client)?;
                }
                game_init_trace::stage(env, Phase::Open, "loader open returned");
                // w1220 P5 review (P1-3, P2-1): what the selected game-target Mixins hook, for
                // the host's answers and registration verdicts. `?` (not computed, or unknown)
                // hooks every game member.
                let hooks = crate::mixin::strings(env, "gameFileChanges")?;
                bridge::try_with(|s| {
                    s.backend
                        .model_context()
                        .settle_game_mixin_hooks(Some(hooks))
                })
                .map_err(|e| format!("{e:?}"))
            });
            game_init_trace::stage(env, Phase::Open, "game Mixin hooks settled");
            // w1220 P5 review (P1-1, P1-2): selection is done (or failed). What the bootstrap
            // pass did before it, which real Fabric does once it uses the game, is accounted
            // here, or waits for that use (`bridge/bootstrap_hold.rs`): the file epoch it set
            // (`loader/fabric.rs` held it) and its registrations' listener verdicts, against the
            // hooks just settled.
            let pass = plan.bootstrap_pass;
            let selected = opened.is_ok();
            // Without a selection the rows are not known, and nothing waits.
            let code = match selected {
                true => crate::mixin::strings(env, "applicationCode")?,
                false => vec!["?".into()],
            };
            bridge::try_with(|s| s.backend.set_application_code(&code))
                .map_err(|e| format!("{e:?}"))?;
            horizon_native_java::epoch_ladder::slot("bootstrap");
            horizon_native_java::epoch_ladder::stage("bootstrap callbacks");
            bootstrap_members = Some(fabric::BootstrapMembers::settle(env, plan, selected)?);
            horizon_native_java::epoch_ladder::slot("open");
            horizon_native_java::epoch_ladder::stage("bootstrap effects after Mixin selection");
            bridge::try_with(|s| s.backend.settle_bootstrap_effects(pass, selected))
                .map_err(|e| format!("{e:?}"))?;
            if opened.is_err() {
                game_init_trace::stop_exact_watch(env);
            }
            opened?;
            if let Some(proofs) = &args.fabric_config.game_effects {
                let selection = crate::game_file_effects::selection();
                let changes = crate::mixin::strings(env, "gameFileChanges")?;
                let digests = crate::game_file_effects::pinned_digests(env, proofs)?;
                let active = proofs.activate(&changes, selection, &digests);
                bridge::try_with(|s| s.backend.game_effects = active)
                    .map_err(|e| format!("{e:?}"))?;
            }
            // H9: the loader and Mixin's selection, before any entrypoint runs.
            open_ms = ms(t);
            rss_after_open = rss();
            if let Some((index, before_open)) = before {
                fabric_boot = bridge::try_with(|s| {
                    json!({
                        "before_open": before_open,
                        "after_open": file_epoch(s),
                        "first_open_refusal": s.context_refusal_at(dispatch, index),
                        "selection_failure": plan.bootstrap_failures.get(prior_failures),
                    })
                })
                .ok();
            }
        } else {
            super::install_game_logging(env, if server { "SERVER" } else { "CLIENT" })?;
            let mut paths = vec![path.display().to_string()];
            extract_nested(&path, &nested_dir, &mut paths)?;
            let jjars = jstrings(env, &paths)?;
            env.call_static_method(
                "decaf/rt/Driver",
                "open",
                "([Ljava/lang/String;Ljava/lang/String;)V",
                &[JValue::Object(&jjars), JValue::Object(&jfacts)],
            )
            .map_err(|_| java_error(env))?;
        }

        // 3. The entrypoints, in Decaf's order.
        let mut ran = 0usize;
        let mut failures = fabric
            .as_mut()
            .map(|p| std::mem::take(&mut p.bootstrap_failures))
            .unwrap_or_default();
        let booted = failures.is_empty();
        // Record outcomes by slot, including adapter and preflight failures.
        // Repeated declarations can have the same stage and class.
        let mut returned = vec![false; if booted { entrypoints.len() } else { 0 }];
        let mut pre_launch = false;
        // The first entrypoint after the game's own start, and the first `preLaunch` one that may
        // have run a class of the game: what is merged into it ran by then.
        let mut started_at = None;
        let mut used_from = None;
        let mut first_unquiet_ep: Option<usize> = None;
        let members = &mut bootstrap_members;
        // What a mod adds to the loader's own storage runs in its stage, after the declared entries.
        if fabric.is_some() {
            env.call_static_method("decaf/rt/fabric/LoaderStorage", "enable", "()V", &[])
                .map_err(|_| java_error(env))?;
        }
        let mut stage = None;
        let mut added = Vec::new();
        let mut next = 0;
        if booted && fabric.is_some() {
            used_from = game_ran()?.map(|why| (0, why));
            if mod_threads_unobserved(env)? {
                first_unquiet_ep = Some(0);
            }
        }
        while booted && next < entrypoints.len() {
            let index = next;
            next += 1;
            game_init_trace::set_current_entrypoint(index);
            let (kind, entry) = &entrypoints[index].clone();
            if fabric.is_some() && kind != "preLaunch" && started_at.is_none() {
                started_at = Some(index);
                start_the_game(env, &mut pre_launch, members, used_from.is_some())?;
                if index != 0 {
                    // Some `preLaunch` entrypoint was dispatched.
                    bridge::try_with(|s| s.keep_registry_sync_after_pre_launch())
                        .map_err(|e| format!("{e:?}"))?;
                }
            }
            if let Some(plan) = fabric.as_mut()
                && stage.replace(kind.clone()).as_ref() != Some(kind)
            {
                // Fabric copies a stage's list when the stage starts.
                match plan.add_entries(env, kind, index, &mut entrypoints) {
                    Ok(new) => {
                        returned.splice(new.start..new.start, new.clone().map(|_| false));
                        added.extend(new);
                    }
                    Err(why) => {
                        // What this stage would run is not known, nor then anything after it.
                        failures.push(format!("{kind}: {why}"));
                        break;
                    }
                }
            }
            enter_pre_launch(env, &mut pre_launch, kind == "preLaunch")?;
            let _ = bridge::try_with(|s| {
                s.next_entrypoint();
                s.note_launch_failures(&failures);
            });
            if args.fabric_config.epoch_ladder {
                diagnostic_slot(&index.to_string());
                horizon_native_java::epoch_ladder::stage(&format!("{kind} {}", entry.class));
            }
            if let Some(reason) = fabric
                .as_ref()
                .and_then(|plan| plan.entry_failures.get(&index))
            {
                failures.push(format!("{kind} {}: {reason}", entry.class));
                continue;
            }
            if let Some(adapter) = &entry.adapter {
                failures.push(format!("{}: adapter {adapter} not supported", entry.class));
                continue;
            }
            if fabric.is_some() && matches!(kind.as_str(), "main" | "client") {
                // Fabric runs both inside `Minecraft.<init>`; `embed.rs` says the same.
                bridge::try_with(|s| s.begin_client_entrypoints()).map_err(|e| format!("{e:?}"))?;
            }
            let cls = env.new_string(&entry.class).map_err(|e| e.to_string())?;
            if kind == "preLaunch" {
                let label = format!("slot {index} {kind} {}", entry.class);
                game_init_trace::stage(env, Phase::PreLaunch, &label);
            }
            bridge::launch_notes::entrypoint(Some(format!("{kind} {}", entry.class)));
            let outcome = fabric::invoke(
                env,
                &cls,
                entry,
                kind,
                fabric.as_ref().unwrap().slots[index],
            );
            bridge::launch_notes::entrypoint(None);
            match outcome.and_then(|v| v.l().map_err(|e| e.to_string())) {
                Ok(o) if o.is_null() => {
                    returned[index] = true;
                    ran += 1;
                }
                Ok(o) => {
                    let text: String = env
                        .get_string((&o).into())
                        .map(Into::into)
                        .unwrap_or_default();
                    failures.push(format!("{kind} {}: {text}", entry.class));
                }
                Err(e) => failures.push(format!("{kind} {}: {e}", entry.class)),
            }
            if !returned[index] {
                // What it left out is not known.
                use_the_game("an entrypoint that failed")?;
            }
            if fabric.is_some() && first_unquiet_ep.is_none() && mod_threads_unobserved(env)? {
                first_unquiet_ep = Some(index);
            }
            if fabric.is_some() {
                if used_from.is_none() {
                    // Fail closed (B1, B2): poll after EVERY entrypoint in every stage regardless
                    // of Mixin config count or `has_outside()`. Any event after an unquiet thread
                    // started or arriving on an off-dispatch thread rolls back conservatively.
                    if let Some(mut why) = game_ran()? {
                        let mut at = first_unquiet_ep.map_or(index, |ep| ep.min(index));
                        if let Some((watch_ep, watch_why)) = game_init_trace::first_outside_event()
                            && watch_ep < at
                        {
                            at = watch_ep;
                            why = watch_why;
                        }
                        used_from = Some((at, why));
                        if kind != "preLaunch"
                            && let Some(members) = members.as_mut()
                        {
                            members.select_again(env, true)?;
                            members.count_outside(env)?;
                        }
                    }
                } else {
                    if let Some((from, _)) = &used_from
                        && *from > 0
                        && game_init_trace::has_pending_proxy_checks()
                        && let Some(facts) = bridge::active_facts()
                    {
                        let _ = game_init_trace::exact_class_outside(env, &facts);
                    }
                    if let Some((watch_ep, watch_why)) = game_init_trace::first_outside_event()
                        && let Some((from, why)) = &mut used_from
                        && watch_ep < *from
                    {
                        *from = watch_ep;
                        *why = watch_why;
                    }
                }
            }
        }
        // Also after a `break`, and for a launch that never booted.
        use_the_game("the end of the entrypoints")?;
        if booted && fabric.is_some() {
            for kind in fabric::stages(&args.kind).1 {
                // A stage no mod declares has no place in the loop above.
                if entrypoints.iter().all(|(stage, _)| stage != kind) {
                    failures.extend(fabric::added_to_undeclared(env, kind));
                }
            }
        }
        if booted && fabric.is_some() && started_at.is_none() {
            // Only `preLaunch` entrypoints, or none.
            start_the_game(env, &mut pre_launch, members, used_from.is_some())?;
        }
        // The game freezes its registries here (`bridge/entity_freeze.rs`).
        failures
            .extend(bridge::try_with(|s| s.freeze_entity_types()).map_err(|e| format!("{e:?}"))?);
        bridge::try_with(|s| s.backend.host().finish_client_entrypoints())
            .map_err(|e| format!("{e:?}"))?;
        let undrained = super::count_undrained_client_tasks()?;
        // As `embed::start_prepared`.
        bridge::mining_speed::measure(env)?;
        let t_ep_end = Instant::now();
        if args.fabric_config.epoch_ladder {
            diagnostic_slot("end");
            horizon_native_java::epoch_ladder::stage("after the last entrypoint");
        }
        if let Some(boot) = &mut fabric_boot {
            boot["after_entrypoints"] = bridge::try_with(file_epoch).ok().into();
        }
        if let Some(plan) = &fabric {
            fabric::record_refused_loads(env, plan)?;
        }
        fabric::record_missing_loads(env)?;
        let t_rel = Instant::now();
        env.call_static_method("decaf/rt/Driver", "releaseStartupCaches", "()V", &[])
            .map_err(|_| java_error(env))?;
        let release_caches_ms = ms(t_rel);
        let t_ver = Instant::now();
        bridge::verify_rewrite_cache(env)?;
        let verify_cache_ms = ms(t_ver);
        let thread_poison = bridge::finish_window(env)?;
        // B3: poll once more after `finish_window` (background threads may have loaded/initialized
        // classes while draining), and if the driver cannot prove all mod threads are quiet, cap
        // `exact_returns` at the last entrypoint proven before the thread started.
        let mod_threads_quiet = thread_poison.is_none();
        if booted && fabric.is_some() {
            if used_from.is_none()
                && let Some(mut why) = game_ran()?
            {
                let mut at =
                    first_unquiet_ep.unwrap_or_else(|| started_at.unwrap_or(entrypoints.len()));
                if let Some((watch_ep, watch_why)) = game_init_trace::first_outside_event()
                    && watch_ep < at
                {
                    at = watch_ep;
                    why = watch_why;
                }
                used_from = Some((at, why));
                if let Some(members) = members.as_mut() {
                    members.select_again(env, true)?;
                    members.count_outside(env)?;
                }
            }
            if let Some((from, _)) = &used_from
                && *from > 0
                && game_init_trace::has_pending_proxy_checks()
                && let Some(facts) = bridge::active_facts()
            {
                let _ = game_init_trace::exact_class_outside(env, &facts);
            }
            if let Some((watch_ep, watch_why)) = game_init_trace::first_outside_event()
                && let Some((from, why)) = &mut used_from
                && watch_ep < *from
            {
                *from = watch_ep;
                *why = watch_why;
            }
            if !mod_threads_quiet {
                let cap = first_unquiet_ep.unwrap_or(0);
                if let Some(members) = members.as_mut()
                    && members.has_outside()
                {
                    members.count_outside(env)?;
                }
                let replace = used_from.as_ref().is_none_or(|(from, _)| *from > cap);
                if replace {
                    let why = format!(
                        "mod threads not proven quiet: {}",
                        thread_poison.as_deref().unwrap_or("unknown")
                    );
                    used_from = Some((cap, why));
                }
            }
        }
        game_init_trace::stop_exact_watch(env);
        let t_trim = Instant::now();
        crate::scale::trim_malloc();
        let trim_ms = ms(t_trim);
        let post_entry_ms = ms(t_ep_end);
        let entry_ms = ms(t);
        let rss_after_entry = rss();
        // FabricLoaderImpl gathers all preLaunch failures before Knot.init
        // aborts. Only subsequent stages are hypothetical, even if a later
        // declaration in the same early stage succeeds.
        let mut failed_prelaunch = false;
        let mut after_failed_prelaunch = false;
        let first_failure = first_failure(
            booted,
            &failures,
            entrypoints
                .iter()
                .zip(&returned)
                .map(|((stage, entry), returned)| {
                    (stage.as_str(), entry.class.as_str(), *returned)
                }),
        );
        let mut first_member = bootstrap_members
            .as_ref()
            .and_then(|members| members.first());
        let has_bootstrap_member = first_member.is_some();
        let use_key = |from: usize| {
            if started_at.is_some_and(|at| from >= at) {
                "game_used_at"
            } else {
                "game_used_in_pre_launch"
            }
        };
        if let (Some(member), Some((from, why))) = (&mut first_member, &used_from) {
            member[use_key(*from)] = why.as_str().into();
        }
        let ended_by = match (first_member, &used_from) {
            (Some(member), _) => Some(member),
            (None, Some((from, why))) => Some(json!({
                "stage": if !mod_threads_quiet && why.starts_with("mod threads") {
                    "threads"
                } else {
                    "unclassified"
                },
                "reason": why,
                use_key(*from): why,
            })),
            (None, None) => None,
        };
        // From here on the real launch may have run code Decaf does not prove exact: either a
        // counted bootstrap/tweaker/application-code member, an unclassified class load/init,
        // a late Mixin config, or an unquiet mod thread. When a bootstrap member exists, the
        // bootstrap boundary (`started_at`) is an upper bound that a later `used_from` cannot push back.
        let void_from = if has_bootstrap_member {
            match (used_from.as_ref().map(|(from, _)| *from), started_at) {
                (Some(used), Some(start)) => Some(used.min(start)),
                (Some(used), None) => Some(used),
                (None, start) => start,
            }
        } else {
            used_from.as_ref().map(|(from, _)| *from)
        };
        // A failed entrypoint counts as one that used the game. The failure is what is certain,
        // unless a bootstrap member already ended the launch at an earlier boundary.
        let failed_there = used_from.is_some()
            && void_from.is_some_and(|from| {
                first_failure["returned_before"] == from
                    && !(has_bootstrap_member && started_at.is_some_and(|start| start <= from))
            });
        let ended = void_from.filter(|_| !failed_there);
        let exact_returns = exact_returns(&first_failure, returned.len(), ended, ended_by);
        // Hooks.startClient/startServer invoke main before the side-specific
        // stage. Fabric collects failures across the whole stage, then throws.
        let mut failed_main = false;
        let mut after_failed_main = false;
        let mut results = Vec::with_capacity(returned.len());
        for (index, ((stage, entry), returned)) in entrypoints.iter().zip(returned).enumerate() {
            if stage == "preLaunch" {
                failed_prelaunch |= !returned;
            } else {
                after_failed_prelaunch |= failed_prelaunch;
            }
            let mut result = json!({
                "stage": stage, "class": entry.class, "returned": returned,
                "after_failed_prelaunch": after_failed_prelaunch,
            });
            if fabric.is_some() && stage == "main" {
                failed_main |= !returned;
            }
            let behind_main = failed_main && matches!(stage.as_str(), "server" | "client");
            if behind_main {
                after_failed_main = true;
                result["after_failed_main"] = true.into();
            }
            let behind_bootstrap =
                has_bootstrap_member && void_from.is_some_and(|from| index >= from);
            if behind_bootstrap {
                result["after_counted_bootstrap"] = true.into();
            }
            if after_failed_prelaunch || behind_bootstrap || behind_main {
                result["hypothetical"] = true.into();
            }
            // Earlier entrypoints that failed inside code of this one's jar. What that code left half
            // done can be why this one returned, which the launch cannot tell.
            if let Some(plan) = &fabric {
                let unfinished: Vec<usize> = fabric::unfinished_by(env, plan.slots[index])?
                    .into_iter()
                    .filter_map(|slot| plan.slots.iter().position(|at| *at == slot))
                    .filter(|failed| *failed < index)
                    .collect();
                if !unfinished.is_empty() {
                    result["jar_left_unfinished_by"] = unfinished.into();
                }
            }
            if added.contains(&index) {
                // In no mod's metadata: a mod put it in the loader's storage.
                result["added"] = true.into();
            }
            results.push(result);
        }
        let add_results = |report: &mut serde_json::Value| {
            report["after_failed_prelaunch"] = after_failed_prelaunch.into();
            report["after_failed_main"] = after_failed_main.into();
            report["after_counted_bootstrap"] =
                (has_bootstrap_member && void_from.is_some()).into();
            report["mod_threads_quiet"] = mod_threads_quiet.into();
            if !mod_threads_quiet {
                report["mod_threads_unquiet"] = json!({
                    "reason": thread_poison,
                    "first_thread_entrypoint": first_unquiet_ep.unwrap_or(0),
                });
            }
            report["first_failure"] = first_failure;
            report["exact_returns"] = exact_returns;
            report["entrypoint_results"] = results.into();
            super::report_undrained_client_tasks(report, undrained);
        };
        // The block each registered `BlockItem` places, as the interpreter settles it. It reads
        // the items' classes: a jar that changed on disk refuses the report (`State::read_jar`).
        bridge::try_with(|s| {
            let _ = s.read_jar(|s| jar.link_block_items(s.backend.host()));
        })
        .map_err(|fail| format!("report session: {fail:?}"))?;
        if args.facts_json {
            let mut report = bridge::try_with(|s| {
                bridge::seal_report(s, &mut failures);
                crate::parity::facts_json(s, &jar, server, ran, &failures, bootstrap, t_all)
            })
            .map_err(|fail| format!("report session: {fail:?}"))?;
            add_results(&mut report);
            report["nested_entrypoints"] =
                json!(fabric.as_ref().is_some_and(|p| p.nested_entrypoints));
            if fabric.is_none() {
                let _ = std::fs::remove_dir_all(&nested_dir);
            }
            return Ok(report);
        }
        let transformed = env
            .get_static_field("decaf/rt/Driver", "loader", "Ldecaf/rt/ModClassLoader;")
            .and_then(|l| l.l())
            .and_then(|l| env.get_field(&l, "transformed", "I"))
            .and_then(|v| v.i())
            .map_err(|e| format!("{e}: {}", java_error(env)))?;

        // H7: what the real Mixin wove, or null when it did not run. Read before the report takes
        // its counts: a selection that changed since the host read it is a counted call.
        let mixin_summary = match &fabric {
            Some(_) => crate::mixin::summary(env)?,
            None => None,
        };

        // 4. The report, in the probe's terms.
        let (mut random_sources, mut timing_dependent) = (json!([]), json!([]));
        let mut report = bridge::try_with(|s| {
            bridge::seal_report(s, &mut failures);
            // Re-verify mapped facts.bin and read the jar first: a mutated facts.bin or
            // refused re-parse of a dropped listener class (lazyparse) is counted, poisons
            // the session and refuses the verdict.
            let _ = s.verify_facts();
            let listeners = s.read_jar(|s| s.backend.host().game_listeners(&jar, server));
            let outside = bridge::outside_context_refusals();
            let reentrant = bridge::reentrant_refusals();
            // A poisoned session's counts (`bridge::State::poison`) are the bridge's own.
            let counted = s.backend.host().unknown_host_call_count()
                + s.refusals.len()
                + s.poison_count()
                + outside
                + reentrant;
            let verdict = match s.report_refused() {
                Some(_) => "refused",
                None => horizon_native_java::verdict::verdict(ran, failures.len(), counted),
            };
            let (registrations, unordered) = bridge::registration_order::report(s);
            // Counted nowhere (`bridge/launch_notes.rs`).
            (random_sources, timing_dependent) = bridge::launch_notes::report(s);
            json!({
                "status": "ok",
                "runtime": "hotspot",
                "kind": args.kind,
                "entrypoints": entrypoints.iter().map(|(_, e)| &e.class).collect::<Vec<_>>(),
                "verdict": verdict,
                // Why the report's own read of the jar was refused, if it was.
                "report_refused": s.report_refused(),
                // H9: false when a bootstrap failure (resolution, Mixin selection) stopped
                // every entrypoint; the pack harness keeps only mods that leave it true.
                "booted": booted,
                "failed": failures,
                "host_calls": s.backend.host_calls,
                "unknown_host_call_count": s.unknown_count(),
                "unknown_host_calls": s.unknown_calls(),
                "bridge_refusals": s.refusals,
                // Why the session stopped answering model calls, if a panic poisoned it.
                "bridge_poisoned": s.poisoned(),
                "outside_context_refusals": outside,
                "reentrant_bridge_refusals": reentrant,
                "registrations": registrations,
                // Rows with no one order in Java, listed by id (`bridge/registration_order.rs`).
                "registration_order_unknown": unordered,
                "listeners": s.backend.host().listener_registrations().count(),
                "game_listeners": match &listeners {
                    Ok(listeners) => json!({
                        "events": listeners.listeners.iter().fold(std::collections::BTreeMap::<String, usize>::new(), |mut m, l| {
                            *m.entry(l.event.name().to_owned()).or_default() += 1; m
                        }),
                        "unsupported": listeners.unsupported,
                    }),
                    Err(refused) => json!({"refused": refused}),
                },
                "lambdas_crossed": s.lambdas_crossed(),
                "lambdas_live": s.live_lambdas(),
                "model_pins": s.model_pin_count(),
                "timing": {
                    "seed_ms": seed_ms, "real_select_ms": select_ms, "jvm_create_ms": create_ms,
                    "bridge_init_ms": bridge_init_ms,
                    "game_logging_ms": fabric.as_ref().map(|p| p.game_logging_ms),
                    "load_and_entry_ms": entry_ms,
                    "open_ms": open_ms, "post_entry_ms": post_entry_ms,
                    "release_caches_ms": release_caches_ms,
                    "verify_cache_ms": verify_cache_ms,
                    "trim_ms": trim_ms,
                    "total_ms": ms(t_all), "classes_transformed": transformed,
                    "resolve_steps": fabric.as_ref().map(|p| p.steps.json()),
                    // Scale-2: classes resolve left dormant, and how many were parsed again.
                    "linked_dormant": fabric.as_ref().map(|p| p.dormant),
                    "linked_revived": horizon_native_java::linked_class_revivals(),
                    "jar_class_reparses": horizon_native_java::jar_class_reparses(),
                    // lazyjars: disk-backed jar reads this launch refused because a jar changed
                    // on disk. Each one also poisoned the bridge session and is counted in
                    // the verdict (`bridge::POISONED_BY_JAR`).
                    "jar_source_refusals": horizon_native_java::jar_source_refusals() - jar_refusals_start,
                },
                "rss_kib": {
                    "start": rss_start.0, "before_vm": rss_before_vm.0, "after_vm": rss_after_vm.0,
                    "after_open": rss_after_open.0, "after_entry": rss_after_entry.0, "hwm": rss_after_entry.1,
                },
            })
        }).map_err(|fail| format!("report session: {fail:?}"))?;
        report["random_sources"] = random_sources;
        report["timing_dependent"] = timing_dependent;
        add_results(&mut report);
        if let Some(plan) = &fabric {
            report["fabric_bootstrap_hold"] =
                bridge::try_with(|s| s.backend.bootstrap_hold_report())
                    .map_err(|e| format!("{e:?}"))?;
            if plan.empty_server_arguments {
                report["fabric_argument_source"] = json!("resolver");
            }
            if args.fabric_config.epoch_ladder {
                report["fabric_epoch_ladder"] =
                    epoch_ladder_json(horizon_native_java::epoch_ladder::take());
                let refusals = bridge::try_with(|s| s.entity_refusals.take())
                    .ok()
                    .flatten();
                report["fabric_entity_build_refusals"] = entity_builds_json(refusals.as_ref());
                report["fabric_entity_factory_refusals"] = entity_refusals_json(refusals);
                let attempts = bridge::try_with(|s| s.backend.host().take_registry_attempts())
                    .ok()
                    .flatten();
                report["fabric_registry_attempts"] = registry_attempts_json(attempts.as_deref());
                report["fabric_vec3_corners"] = bridge::vec3_trace::report(env);
                report["fabric_first_game_touch"] = crate::first_touch::report(env);
                report["fabric_game_initialization"] = game_init_trace::report(|id| {
                    bridge::try_with(|s| s.member_text(id))
                        .unwrap_or_else(|_| format!("route {id}"))
                });
            }
            if args.fabric_config.game_effects.is_some() {
                report["game_file_selection_sha256"] =
                    bridge::try_with(|s| s.backend.game_effects.digest.clone())
                        .map_err(|e| format!("{e:?}"))?
                        .into();
                report["game_file_proofs_active"] =
                    bridge::try_with(|s| s.backend.game_effects.len())
                        .map_err(|e| format!("{e:?}"))?
                        .into();
            }
            report["block_registry_unknown"] = bridge::try_with(|s| s.block_registry_unknown())
                .map_err(|e| format!("{e:?}"))?
                .as_deref()
                .into();
            report["unordered_registry_walks"] =
                bridge::try_with(|s| bridge::registration_order::walks(s))
                    .map_err(|e| format!("{e:?}"))?
                    .into();
            // No registry's order or contents is known after this many rows, if so.
            report["registration_order_unknown_from"] =
                bridge::try_with(bridge::registration_order::lost)
                    .map_err(|e| format!("{e:?}"))?
                    .into();
            report["fabric_boot"] = fabric_boot.into();
            report["nested_entrypoints"] = json!(plan.nested_entrypoints);
            report["mixin_configs"] = json!(plan.configs);
            report["mixin"] = mixin_summary.into();
            report["bootstrap_callbacks"] = bootstrap_members
                .as_ref()
                .map(fabric::BootstrapMembers::report)
                .into();
            // M1: the decisions the host's own Mixin index follows (`Counted.decided`); null when
            // it has none and still reads the interpreter's plugin sessions. When no Mixin configs
            // ran (`report["mixin"]` is null) and `--mixin-selection` was requested, expose the
            // empty host selection under `mixin_host_index` without changing `report["mixin"]`.
            if report["mixin"].is_object() {
                report["mixin"]["host_index"] =
                    bridge::try_with(|s| host_index(s, &args.mixin_selection))
                        .map_err(|e| format!("{e:?}"))?;
            } else if !args.mixin_selection.is_empty() {
                report["mixin_host_index"] =
                    bridge::try_with(|s| host_index(s, &args.mixin_selection))
                        .map_err(|e| format!("{e:?}"))?;
            }
            report["entrypoint_stages"] =
                json!(entrypoints.iter().map(|(kind, _)| kind).collect::<Vec<_>>());
        } else {
            let _ = std::fs::remove_dir_all(&nested_dir);
        }

        let speeds = bridge::try_with(|s| {
            horizon_native_java::measured_mining_speeds(s.backend.host().registrations())
        })
        .map_err(|e| format!("{e:?}"))?;
        if !speeds.is_empty() {
            report["mining_speeds"] = json!(speeds);
        }

        // H9 (docs/hotspot/scale.md): phases and memory pools, after every field above is read
        // (DECAF_SCALE_GC collects, which clears weak references).
        report["scale"] = crate::scale::snapshot(env)?;
        if let Some(substr) = &args.bench_listener {
            report["tick_bench"] = tick_bench(env, substr, args.tick_loop.as_deref())
                .unwrap_or_else(|e| json!({"error": e}));
        }
        if args.crossings {
            report["crossings"] = crossings(env).unwrap_or_else(|e| json!({"error": e}));
        }
        report["rss_kib"]["end"] = rss().0.into();
        report["rss_kib"]["hwm_end"] = rss().1.into();
        Ok(report)
    })?;
    // Stage 1 (B1', m5, m6): cooperative teardown and post-teardown durable ledger re-read so
    // any late post-close refusal or count lands in Session 1's report and never yields ran-clean.
    fold_late_events(&mut report, &bridge::session_late_events(session_id))?;
    Ok(report)
}

/// What the bootstrap pass did to the files waits no longer (`bridge/bootstrap_hold.rs`).
fn use_the_game(why: &str) -> Result<(), String> {
    bridge::try_with(|s| s.backend.release_bootstrap_effects(why)).map_err(|e| format!("{e:?}"))
}

/// The game folder's files for the report: length and digest, or null where unknown.
fn game_files() -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let files = bridge::try_with(|s| s.backend.model_context().files_below("/horizon/game"));
    let files = match files {
        Ok(files) => files,
        Err(why) => return json!({ "error": format!("{why:?}") }),
    };
    let rows = files.into_iter().map(|(path, bytes)| {
        let known = bytes.map(|bytes| {
            let digest = Sha256::digest(&bytes);
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            json!({ "length": bytes.len(), "sha256": hex })
        });
        (path, known.into())
    });
    serde_json::Value::Object(rows.collect())
}

/// Tell the host whether the code that runs next runs before the game's bootstrap.
fn enter_pre_launch(env: &mut jni::JNIEnv, now: &mut bool, before: bool) -> Result<(), String> {
    if *now == before {
        return Ok(());
    }
    *now = before;
    bridge::try_with(|s| {
        s.backend.host().set_resource_key_pre_launch(before);
        s.promote_static_keys(env)
    })
    .map_err(|e| format!("{e:?}"))?
    .map_err(|e| format!("{e:?}"))
}

/// `preLaunch` is over, and the launch class starts the game's own bootstrap. Decaf runs none of it.
/// What the mods' Mixins put there is counted by now, or here, if an entrypoint changed the selection
/// or (`used`) used the game.
fn start_the_game(
    env: &mut jni::JNIEnv,
    pre_launch: &mut bool,
    members: &mut Option<fabric::BootstrapMembers>,
    used: bool,
) -> Result<(), String> {
    game_init_trace::close(env, game_files);
    use_the_game("the end of preLaunch")?;
    enter_pre_launch(env, pre_launch, false)?;
    horizon_native_java::epoch_ladder::stage("the game's bootstrap");
    if let Some(members) = members {
        members.select_again(env, used)?;
    }
    bridge::try_with(|s| s.end_bootstrap()).map_err(|e| format!("{e:?}"))
}

/// Why a class of the game may have run by now, and with it what is merged into it.
fn game_ran() -> Result<Option<String>, String> {
    bridge::try_with(|s| s.game_ran_in_pre_launch()).map_err(|e| format!("{e:?}"))
}

/// B3: whether any supervised mod thread, task, pool, or scheduled task is not yet proven quiet.
fn mod_threads_unobserved(env: &mut jni::JNIEnv) -> Result<bool, String> {
    env.call_static_method(
        "decaf/rt/sandbox/ModThreads",
        "hasUnobservedActivity",
        "()Z",
        &[],
    )
    .and_then(|v| v.z())
    .map_err(|_| java_error(env))
}

/// The report's `exact_returns`: how many entrypoints returned before the first failure and before
/// the first point where the real launch runs code of a mod that Decaf counts and does not run, and
/// which of the two came first. What returned later was given a state the real launch need not have.
fn exact_returns(
    first_failure: &serde_json::Value,
    entrypoints: usize,
    void_from: Option<usize>,
    first_member: Option<serde_json::Value>,
) -> serde_json::Value {
    let failed = first_failure["returned_before"]
        .as_u64()
        .map(|n| n as usize);
    // Nothing fails before the first failure, so its count is also its index.
    match void_from {
        Some(from) if failed.is_none_or(|failed| from <= failed) => {
            json!({ "count": from, "ended_by": first_member })
        }
        _ => json!({
            "count": failed.unwrap_or(entrypoints),
            "ended_by": failed.map(|_| {
                json!({
                    "stage": first_failure["stage"],
                    "class": first_failure["class"],
                    "reason": first_failure["reason"],
                })
            }),
        }),
    }
}

/// The report's `first_failure`: the first thing in launch order that did not return, and how many
/// entrypoints returned before it. The order is the game's: Loader's own start with Mixin's
/// selection, every `preLaunch` entrypoint, then those of the later stages. The null value: nothing
/// failed.
fn first_failure<'a>(
    booted: bool,
    failures: &[String],
    entrypoints: impl Iterator<Item = (&'a str, &'a str, bool)>,
) -> serde_json::Value {
    let row = |stage: &str, class: &str, returned: usize, why: Option<&String>| {
        let why = why.map(|text| text.lines().next().unwrap_or_default());
        json!({"stage": stage, "class": class, "returned_before": returned, "reason": why})
    };
    if !booted {
        return row("open", "", 0, failures.first());
    }
    for (before, (stage, class, returned)) in entrypoints.enumerate() {
        if !returned {
            let mark = format!("{class}: ");
            let why = failures.iter().find(|text| text.contains(&mark));
            return row(stage, class, before, why);
        }
    }
    serde_json::Value::Null
}

/// The CLI has already serialized the host by teardown. Apply the same delta
/// as the embedder, once per event even when it has several attributed owners.
fn fold_late_events(
    report: &mut serde_json::Value,
    late: &[bridge::AttributedEvent],
) -> Result<(), String> {
    if late.is_empty() {
        return Ok(());
    }
    let mut failures = Vec::new();
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for event in late {
        bridge::append_failures(&mut failures, event);
        *counts
            .entry(format!("bridge: {}", bridge::late_event_hook(event)))
            .or_default() += 1;
    }
    report["late_mod_thread_events"] = json!(late.len());
    // A report-level refusal or zero successful entrypoints still wins. For
    // every other verdict, a new failed stage makes the launch partial.
    let refused = report["verdict"] == "refused";
    if report.get("counted_calls").is_some() {
        for (key, n) in counts {
            let entry = &mut report["counted_calls"][key];
            *entry = json!(entry.as_u64().unwrap_or_default() + n as u64);
        }
        if let Some(phase) = report["phases"]
            .as_array_mut()
            .and_then(|phases| phases.last_mut())
        {
            let rows = phase["failures"]
                .as_array_mut()
                .ok_or("missing phase failures")?;
            rows.extend(failures.iter().cloned().map(serde_json::Value::String));
        }
        if !refused {
            let mut reasons = Vec::new();
            if report["verdict"] == "partial"
                && let Some(reason) = report["reason"].as_str()
            {
                reasons.push(reason.to_owned());
            }
            reasons.extend(failures);
            report["reason"] = json!(reasons.join("\n"));
            report["verdict"] = json!("partial");
        }
    } else {
        let previous: Vec<(String, usize)> =
            serde_json::from_value(report["unknown_host_calls"].take())
                .map_err(|e| format!("read host counts: {e}"))?;
        for (key, n) in previous {
            *counts.entry(key).or_default() += n;
        }
        report["unknown_host_calls"] = json!(counts.into_iter().collect::<Vec<_>>());
        report["unknown_host_call_count"] = json!(
            report["unknown_host_call_count"]
                .as_u64()
                .ok_or("missing host count")?
                + late.len() as u64
        );
        report["failed"]
            .as_array_mut()
            .ok_or("missing failures")?
            .extend(failures.into_iter().map(serde_json::Value::String));
        if !refused {
            report["verdict"] = json!("ran-partial");
        }
    }
    Ok(())
}

#[cfg(test)]
mod exact_returns_tests {
    use super::*;

    const MEMBER: &str = "demo.mixin.Boot";

    /// (`first_failure.returned_before`, `exact_returns.count`, what ended it).
    fn numbers(
        booted: bool,
        void_from: Option<usize>,
        entries: &[(&str, &str, bool)],
    ) -> (Option<u64>, u64, String) {
        let failures = ["main demo.B: broken".to_owned()];
        let failure = first_failure(booted, &failures, entries.iter().copied());
        let member = json!({ "stage": "bootstrap", "class": MEMBER });
        let exact = exact_returns(&failure, entries.len(), void_from, Some(member));
        let end = match &exact["ended_by"] {
            serde_json::Value::Null => "none".to_owned(),
            end => format!("{} {}", end["stage"], end["class"]).replace('"', ""),
        };
        let count = exact["count"].as_u64().unwrap();
        (failure["returned_before"].as_u64(), count, end)
    }

    /// What returned after counted code of the bootstrap is not exact, and a failure before it
    /// comes first.
    #[test]
    fn exact_returns_end_at_the_first_failure_or_counted_member() {
        let entries = [
            ("preLaunch", "demo.P", true),
            ("preLaunch", "demo.Q", true),
            ("main", "demo.A", true),
            ("main", "demo.B", false),
        ];
        let member = format!("bootstrap {MEMBER}");
        let row = |failed, count, end: &str| (failed, count, end.to_owned());
        assert_eq!(numbers(true, Some(2), &entries), row(Some(3), 2, &member));
        // A `preLaunch` entrypoint used the game: it is not exact itself.
        assert_eq!(numbers(true, Some(1), &entries), row(Some(3), 1, &member));
        assert_eq!(
            numbers(true, None, &entries),
            row(Some(3), 3, "main demo.B")
        );
        assert_eq!(numbers(true, Some(2), &entries[..3]), row(None, 2, &member));
        assert_eq!(numbers(true, None, &entries[..3]), row(None, 3, "none"));
        // Both at one entrypoint: the bootstrap runs before it.
        assert_eq!(numbers(true, Some(3), &entries), row(Some(3), 3, &member));
        let early = [("preLaunch", "demo.P", false), ("main", "demo.A", true)];
        assert_eq!(
            numbers(true, Some(1), &early),
            row(Some(0), 0, "preLaunch demo.P")
        );
        // Mixin's selection failed: nothing started.
        assert_eq!(numbers(false, None, &[]), row(Some(0), 0, "open "));
    }
}

#[cfg(test)]
mod late_report_tests {
    use super::*;

    #[test]
    fn late_events_count_once_per_event_and_keep_refusals() {
        let event = bridge::AttributedEvent {
            mod_ids: vec!["a".into(), "b".into()],
            stage: "main".into(),
            thread_name: "worker".into(),
            reason: "reason".into(),
            counted: false,
            post_close: true,
        };
        let key = "bridge: hotspot: late mod-thread event (a, b): reason";
        let late = [event.clone(), event];
        let mut report = json!({"verdict":"refused", "unknown_host_calls":[[key, 1]],
            "unknown_host_call_count":1, "failed":["prior"]});
        fold_late_events(&mut report, &late).unwrap();
        assert_eq!(report["verdict"], "refused");
        assert_eq!(report["unknown_host_calls"], json!([[key, 3]]));
        assert_eq!(report["unknown_host_call_count"], 3);
        assert_eq!(report["failed"].as_array().unwrap().len(), 5);
        let mut census = json!({"verdict":"partial","reason":"prior","counted_calls":{},
            "phases":[{"stage":"entrypoints","failures":["prior"]}]});
        fold_late_events(&mut census, &late).unwrap();
        assert_eq!(census["counted_calls"][key], 2);
        assert_eq!(census["phases"][0]["failures"], report["failed"]);
        assert_eq!(census["reason"].as_str().unwrap().lines().count(), 5);
    }
}

#[cfg(test)]
mod stale_surface_tests {
    //! A Fabric or Servux run on the stale `70d9b323f` shim surface is refused before anything
    //! of the pack runs (r21 review F5): the jar is never opened (it does not exist here), the
    //! real loader never selects, and no VM is created. A surface with any other digest goes
    //! on to the launch.

    use super::{Args, run};

    fn args(dir: &std::path::Path, digest: &str, facts_json: bool) -> Args {
        let facts = dir.join(format!("facts-{digest}.txt"));
        std::fs::write(&facts, format!("# decaf-shims 1 {digest}\n")).unwrap();
        Args {
            cmd: "run".into(),
            report_file: None,
            facts: facts.display().to_string(),
            cp: String::new(),
            kind: "main".into(),
            facts_json,
            bench_listener: None,
            crossings: false,
            mixin_selection: Vec::new(),
            tick_loop: None,
            collect_per_firing: false,
            gc_between: false,
            use_block: false,
            clicked: None,
            player: false,
            respawns: Vec::new(),
            leave: None,
            join: None,
            n: 1,
            jars: vec![dir.join("absent-mod.jar").display().to_string()],
            links: Vec::new(),
            fabric_config: Default::default(),
            config_error: None,
        }
    }

    #[test]
    fn a_fabric_or_servux_run_on_the_stale_70d9b323f_surface_is_refused_before_the_pack() {
        let dir = tempfile::tempdir().unwrap();
        // Its own facts cache: the facts files here are written by this test, and a shared cache
        // once answered another test's digest for them (wave 1220 stale-surface flake).
        let _cache = crate::facts::PrivateFactsCache::under(&dir.path().join("cache"));
        for (stale, release) in [
            (
                "a38186c5b7f1b00e3ddecb61dd7ab89ddba1a742c1daade72d90b2c68ef4a436",
                "Fabric",
            ),
            (
                "8ac2c32df81e63a3679abd9ed39280c7c182db2cf682417e79a884eeb63fcef9",
                "Servux",
            ),
        ] {
            let mut owner = None;
            let refused = run(
                &args(dir.path(), stale, false),
                &mut owner,
                &mut None,
                &mut None,
            );
            let expected = format!("refused: stale {release} shim release 70d9b323f:");
            assert!(
                refused.as_ref().is_err_and(|e| e.starts_with(&expected)),
                "{refused:?}"
            );
            assert!(owner.is_none(), "a VM was created");
            let census = run(
                &args(dir.path(), stale, true),
                &mut owner,
                &mut None,
                &mut None,
            )
            .unwrap();
            assert_eq!(census["verdict"], "refused", "{census}");
            assert_eq!(census["stage"], "shims", "{census}");
            assert!(
                census["reason"]
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("stale {release} shim release 70d9b323f:")),
                "{census}"
            );
            assert!(owner.is_none(), "a VM was created");
        }
    }
}

#[cfg(test)]
mod epoch_ladder_tests {
    use super::{
        entity_builds_json, entity_refusals_json, epoch_ladder_json, registry_attempts_json,
    };
    use crate::bridge::entity_refusals::{Blocker, BuildState, Companion, Refusals};
    use horizon_native_java::epoch_ladder::{Ladder, Row};
    use serde_json::json;

    /// The report field names the first transition, keeps every row and groups by slot.
    #[test]
    #[allow(clippy::field_reassign_with_default)] // `Ladder` has a private field.
    fn the_report_names_the_first_transition() {
        assert_eq!(epoch_ladder_json(None), serde_json::Value::Null);
        let row = |seq, slot: &str, member: &str, already| Row {
            seq,
            slot: slot.into(),
            member: member.into(),
            tier: "Other".into(),
            already,
        };
        let mut ladder = Ladder::default();
        ladder.next = 2;
        ladder.rows = vec![
            row(0, "3", "demo/A#a()V", false),
            row(1, "end", "demo/B#b()V", true),
        ];
        ladder.transitions = vec![ladder.rows[0].clone()];
        ladder.by_slot = vec![
            ("3".into(), vec![("demo/A#a()V".into(), 1)]),
            ("end".into(), vec![("demo/B#b()V".into(), 1)]),
        ];
        let report = epoch_ladder_json(Some(ladder));
        assert_eq!(
            report["first_transition"],
            json!({"seq": 0, "slot": "3", "member": "demo/A#a()V", "tier": "Other",
                "already_unknown": false})
        );
        assert_eq!(report["attempts"], 2);
        assert_eq!(report["rows"].as_array().unwrap().len(), 2);
        assert_eq!(
            report["by_slot"][1],
            json!({"slot": "end", "members": [{"member": "demo/B#b()V", "attempts": 1}]})
        );
        assert!(
            report.get("causes").is_none(),
            "no cause list was requested"
        );
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)] // Both have private fields.
    fn a_clients_causes_name_the_rule_the_place_and_the_paths() {
        use horizon_native_java::epoch_ladder::{Cause, Causes, Site, Source};
        let cause = |seq, slot: &str, source, site| Cause {
            seq,
            slot: slot.into(),
            stage: "client demo.Main".into(),
            source,
            member: "demo/A#a()V".into(),
            tier: "Other".into(),
            already: seq > 0,
            paths: vec!["/horizon/game/config/a.toml".into()],
            worker: false,
            site,
            attempts: 2,
        };
        let mut causes = Causes::default();
        causes.noted = 6;
        causes.kept = vec![
            cause(0, "checks", Source::Counted, Site::None),
            cause(
                1,
                "3",
                Source::Hooked,
                Site::Frames(vec!["demo.Main.run(Main.java:3)".into()]),
            ),
            cause(2, "3", Source::Hooked, Site::Limit),
        ];
        let mut ladder = Ladder::default();
        ladder.causes = Some(causes);
        let report = epoch_ladder_json(Some(ladder));
        assert_eq!(
            report["causes"]["rows"][1],
            json!({"seq": 1, "slot": "3", "stage": "client demo.Main",
                "source": "mixin_hooked_answer", "member": "demo/A#a()V", "tier": "Other",
                "already_unknown": true, "paths": ["/horizon/game/config/a.toml"],
                "worker": false, "discarded": false, "site": ["demo.Main.run(Main.java:3)"],
                "site_limit": false, "attempts": 2})
        );
        let rows = &report["causes"]["rows"];
        assert_eq!(
            (&rows[0]["discarded"], &rows[0]["site"]),
            (&json!(true), &json!(null))
        );
        assert_eq!(
            (&rows[2]["site_limit"], &rows[2]["site"]),
            (&json!(true), &json!(null))
        );
        assert_eq!(report["causes"]["attempts"], 6);
    }

    #[test]
    fn the_report_names_every_blocker_of_a_build() {
        assert_eq!(entity_builds_json(None), serde_json::Value::Null);
        let mut refusals = Refusals::at("7");
        refusals.begin();
        refusals.note("owner_unknown", Some("demo/Type"));
        let blockers = vec![
            Blocker {
                owner: Some("demo/Type"),
                checks: vec!["owner_unknown", "host_selection_hooked"],
                mixins: Some((vec!["demo/TypeMixin".into()], false)),
            },
            Blocker {
                owner: None,
                checks: vec!["surface_unpinned"],
                mixins: None,
            },
        ];
        refusals.refuse_build(
            "demo/B#build()V".into(),
            BuildState {
                blockers: Some(blockers),
                call: vec!["loot_unknown"],
                unchecked: vec!["builder_mixins"],
            },
        );
        assert_eq!(
            entity_builds_json(Some(&refusals)),
            json!({"refused": 1, "rows_kept": 64, "rows": [{
                "seq": 0, "slot": "7", "member": "demo/B#build()V", "check": "owner_unknown",
                "owner": "demo/Type", "blockers": 0, "call": ["loot_unknown"],
                "unchecked": ["builder_mixins"]
            }], "blocker_sets": [[
                {"owner": "demo/Type", "checks": ["owner_unknown", "host_selection_hooked"],
                    "mixins": ["demo/TypeMixin"], "exact": false},
                {"owner": null, "checks": ["surface_unpinned"], "mixins": null, "exact": false}
            ]]})
        );
        assert_eq!(
            entity_refusals_json(Some(refusals)),
            json!({"refused": 0, "rows_kept": 64, "rows": []})
        );
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)] // `RegistryAttempts` has a private field.
    fn the_report_names_the_operands_of_a_registry_call() {
        use horizon_native_java::registry_attempts::{
            Operand, Operands, RegistryAttempts, Row, Status,
        };
        assert_eq!(registry_attempts_json(None), serde_json::Value::Null);
        let row = |seq, status, operands| Row {
            seq,
            slot: "16".into(),
            member: "demo/R#get()V".into(),
            status,
            host_total: 9,
            rewound: false,
            operands,
        };
        let mut attempts = RegistryAttempts::default();
        attempts.counted = 1;
        attempts.refused = 1;
        attempts.rows = vec![
            row(0, Status::Counted, None),
            row(
                1,
                Status::Refused,
                Some(Operands {
                    registry: Operand::Registry("minecraft:block".into()),
                    ids: vec![
                        Operand::Id("demo:a".into()),
                        Operand::Key {
                            registry: None,
                            id: Some("demo:b".into()),
                        },
                        Operand::Placeholder("demo/A#a()V".into()),
                        Operand::Null,
                        Operand::Unnamed("JarObject".into()),
                        Operand::TooLong,
                    ],
                }),
            ),
        ];
        assert_eq!(
            registry_attempts_json(Some(&attempts)),
            json!({"attempts": 2, "counted": 1, "refused": 1, "threw": 0, "rows_kept": 512,
            "rows": [
                {"seq": 0, "slot": "16", "member": "demo/R#get()V", "status": "counted",
                    "host_total": 9, "rewound": false, "registry": null, "ids": null},
                {"seq": 1, "slot": "16", "member": "demo/R#get()V", "status": "refused",
                    "host_total": 9, "rewound": false,
                    "registry": {"registry": "minecraft:block"},
                    "ids": [{"id": "demo:a"}, {"key": {"registry": null, "id": "demo:b"}},
                        {"placeholder": "demo/A#a()V"}, {"null": true},
                        {"unnamed": "JarObject"}, {"too_long": true}]}
            ]})
        );
    }

    #[test]
    fn the_report_names_the_check_that_refused_a_factory() {
        assert_eq!(entity_refusals_json(None), serde_json::Value::Null);
        let mut refusals = Refusals::at("open");
        refusals.slot("16");
        refusals.begin();
        refusals.note("mixin_targeted", Some("demo/Vec"));
        let vec = Companion {
            owner: "demo/Vec".into(),
            known: true,
            targeted: Some(true),
            mixins: Some(vec!["demo/VecMixin".into()]),
        };
        refusals.refuse("demo/B#of()V".into(), vec![vec]);
        assert_eq!(
            entity_refusals_json(Some(refusals)),
            json!({"refused": 1, "rows_kept": 64, "rows": [{
                "seq": 0, "slot": "16", "member": "demo/B#of()V", "check": "mixin_targeted",
                "owner": "demo/Vec", "touched": [{"owner": "demo/Vec", "known": true,
                    "targeted": true, "mixins": ["demo/VecMixin"]}]
            }]})
        );
    }
}
