//! Linux release benchmark. Each input line is a path to one physical pack slot.
use horizon_native_java::{
    BootstrapUnit, ExecutionBudget, NativeJar, StdHost, dependencies, neoforge_imc::ImcBus,
    pack_mixin_refusal, run_bootstrap_injectors,
};
use std::{
    error::Error,
    fs,
    io::{self, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn budget() -> ExecutionBudget {
    ExecutionBudget::within(Duration::from_secs(30))
}

fn sample(stage: &str, slot: usize, started: Instant) -> Result<()> {
    let us = started.elapsed().as_micros();
    let status = fs::read_to_string("/proc/self/status")?;
    let rss = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:")?.split_whitespace().next())
        .ok_or("missing VmRSS")?;
    println!("sample\t{stage}\t{slot}\t{rss}\t{us}");
    Ok(())
}

#[derive(Default)]
struct Outcomes {
    ran: usize,
    failed: usize,
    inject_errors: usize,
}

fn run(slot: usize, jar: &NativeJar, host: &mut StdHost, outcomes: &mut Outcomes) {
    let entries = jar.role_entrypoints(false);
    let mut failed = Vec::new();
    let before = outcomes.ran;
    for (kind, entry) in &entries {
        let result = match &entry.adapter {
            Some(adapter) => Err(format!("unsupported adapter {adapter}")),
            None => catch_unwind(AssertUnwindSafe(|| {
                jar.execute_with_budget(
                    &entry.class,
                    entry.method.as_deref(),
                    kind,
                    host,
                    &budget(),
                )
            }))
            .map_err(|_| "interpreter panic".to_string())
            .and_then(|result| result.map_err(|error| error.to_string())),
        };
        match result {
            Ok(_) => outcomes.ran += 1,
            Err(error) => {
                eprintln!("entrypoint\t{slot}\t{kind}\t{}\t{error}", entry.class);
                failed.push(entry.class.as_str());
                outcomes.failed += 1;
            }
        }
    }
    if outcomes.ran > before {
        let errors = catch_unwind(AssertUnwindSafe(|| {
            jar.inject_event_subscribers(host, &budget(), &failed)
        }))
        .unwrap_or_else(|_| vec!["subscriber injection panicked".into()]);
        outcomes.inject_errors += errors.len();
    }
}

fn bootstrap(units: &mut [BootstrapUnit<'_>]) -> bool {
    match catch_unwind(AssertUnwindSafe(|| {
        run_bootstrap_injectors(units, &budget())
    })) {
        Ok(errors) if errors.is_empty() => true,
        result => {
            eprintln!("bootstrap failed: {result:?}");
            false
        }
    }
}

/// The interpreter cannot apply Mixin, so it runs no pack that has any (`pack_mixins.rs`, as the
/// mod's launchers check a pack). Checked from the jars' bytes before anything is loaded: a
/// refused pack is reported on stderr and its `counts` line runs nothing (`refused` is every
/// slot, `booted` 0), whatever the mode.
fn mixin_refusal(paths: &[PathBuf]) -> Result<Option<String>> {
    let mut jars = Vec::with_capacity(paths.len());
    for path in paths {
        jars.push((path.to_str().ok_or("non-UTF-8 jar name")?, fs::read(path)?));
    }
    let refusal = pack_mixin_refusal(jars.iter().map(|(name, bytes)| (*name, bytes.as_slice())));
    Ok(refusal.map(|refusal| refusal.to_string()))
}

/// The output of a pack [`mixin_refusal`] refused: the samples a run prints, and a `counts` line
/// that loaded, booted and ran nothing.
fn report_refusal(paths: &[PathBuf], reason: &str, started: Instant) -> Result<()> {
    eprintln!("mixins\trefused\t{reason}");
    sample("loaded", paths.len(), started)?;
    sample("done", paths.len(), started)?;
    println!("counts\t0\t{}\t0\t0\t0\t0\t0\t0\t0", paths.len());
    io::stdout().flush()?;
    Ok(())
}

fn server() -> StdHost {
    StdHost::new()
        .with_environment_type("SERVER")
        .with_game_version("26.3")
}

fn shared(
    paths: &[PathBuf],
    started: Instant,
    continue_on_boot_failure: bool,
    finish: impl FnOnce(Vec<(NativeJar, bool)>, StdHost),
) -> Result<()> {
    if let Some(reason) = mixin_refusal(paths)? {
        report_refusal(paths, &reason, started)?;
        finish(Vec::new(), server());
        return Ok(());
    }
    let mut host = server();
    let bus = ImcBus::new();
    let mut jars = Vec::with_capacity(paths.len());
    let mut refused = 0;
    for (i, path) in paths.iter().enumerate() {
        let jar = NativeJar::from_path(path)?;
        let key = path.to_str().ok_or("non-UTF-8 jar name")?;
        // Keep the primary as the probe does. All later roots link against the same host.
        let accepted = if i == 0 {
            host = jar.try_seed_host(host)?;
            bus.join(key, &jar, &mut host);
            true
        } else {
            match host.link_jar(key, &jar) {
                Ok(_) => true,
                Err(error) => {
                    eprintln!("link\t{}\t{}\t{error}", i + 1, path.display());
                    refused += 1;
                    false
                }
            }
        };
        if accepted {
            bus.add_mods(&jar);
        }
        jars.push((jar, accepted));
        sample("load", i + 1, started)?;
    }
    sample("loaded", paths.len(), started)?;
    let booted = if let Some((first, _)) = jars.first() {
        bootstrap(&mut [BootstrapUnit {
            runner: first,
            host: &mut host,
            sources: jars
                .iter()
                .filter(|(_, ok)| *ok)
                .map(|(jar, _)| jar)
                .collect(),
        }])
    } else {
        true
    };
    let mut outcomes = Outcomes::default();
    for (i, (jar, accepted)) in jars.iter().enumerate() {
        if *accepted && (booted || continue_on_boot_failure) {
            run(i + 1, jar, &mut host, &mut outcomes);
        }
        sample("entry", i + 1, started)?;
    }
    sample("done", paths.len(), started)?;
    println!(
        "counts\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        paths.len() - refused,
        refused,
        u8::from(booted),
        outcomes.ran,
        outcomes.failed,
        outcomes.inject_errors,
        host.calls().len(),
        host.invocations().len(),
        host.unknown_host_call_count()
    );
    // A profiler's exit snapshot must see the live pack. End after flushing and before teardown.
    io::stdout().flush()?;
    finish(jars, host);
    Ok(())
}

fn sunrise(paths: &[PathBuf], started: Instant) -> Result<()> {
    if let Some(reason) = mixin_refusal(paths)? {
        report_refusal(paths, &reason, started)?;
        std::process::exit(0)
    }
    let mut jars = Vec::with_capacity(paths.len());
    for (i, path) in paths.iter().enumerate() {
        jars.push(NativeJar::from_bytes(&fs::read(path)?)?);
        sample("parse", i + 1, started)?;
    }
    let refs: Vec<_> = paths
        .iter()
        .zip(&jars)
        .map(|(p, j)| (p.to_str().unwrap(), j))
        .collect();
    let plan = dependencies::plan(&refs);
    let bus = ImcBus::new();
    for &i in &plan.order {
        if !plan.missing.contains_key(&i) {
            bus.add_mods(&jars[i]);
        }
    }
    let mut prepared = Vec::new();
    for (pos, &i) in plan.order.iter().enumerate() {
        let jar = &jars[i];
        if !plan.missing.contains_key(&i) && !jar.role_entrypoints(false).is_empty() {
            let host = jar.try_seed_host(server()).and_then(|mut host| {
                bus.join(refs[i].0, jar, &mut host);
                for &dep in plan.links_for(i) {
                    host.link_jar(refs[dep].0, &jars[dep])
                        .map_err(|e| e.to_string())?;
                }
                Ok(host)
            });
            match host {
                Ok(host) => prepared.push((i, host)),
                Err(error) => eprintln!("prepare\t{}\t{error}", i + 1),
            }
        }
        sample("load", pos + 1, started)?;
    }
    sample("loaded", paths.len(), started)?;
    let mut units: Vec<_> = prepared
        .iter_mut()
        .map(|(i, host)| BootstrapUnit {
            runner: &jars[*i],
            host,
            sources: vec![&jars[*i]],
        })
        .collect();
    let booted = bootstrap(&mut units);
    let mut outcomes = Outcomes::default();
    for (pos, (i, host)) in prepared.iter_mut().enumerate() {
        if booted {
            run(*i + 1, &jars[*i], host, &mut outcomes);
        }
        sample("entry", pos + 1, started)?;
    }
    sample("done", paths.len(), started)?;
    let calls: usize = prepared.iter().map(|(_, h)| h.calls().len()).sum();
    let invocations: usize = prepared.iter().map(|(_, h)| h.invocations().len()).sum();
    let unknown: usize = prepared
        .iter()
        .map(|(_, h)| h.unknown_host_call_count())
        .sum();
    println!(
        "counts\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        prepared.len(),
        paths.len() - prepared.len(),
        u8::from(booted),
        outcomes.ran,
        outcomes.failed,
        outcomes.inject_errors,
        calls,
        invocations,
        unknown
    );
    io::stdout().flush()?;
    std::process::exit(0)
}

pub fn measure(finish: impl FnOnce(Vec<(NativeJar, bool)>, StdHost)) -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode, manifest] = args.as_slice() else {
        return Err("usage: pack-memory-slope <shared|shared-diagnostic|sunrise> PATHS.txt".into());
    };
    let paths: Vec<_> = fs::read_to_string(Path::new(manifest))?
        .lines()
        .map(PathBuf::from)
        .collect();
    let started = Instant::now();
    sample("start", 0, started)?;
    match mode.as_str() {
        "shared" | "shared-diagnostic" => {
            shared(&paths, started, mode == "shared-diagnostic", finish)
        }
        "sunrise" => sunrise(&paths, started),
        _ => Err("unknown mode".into()),
    }
}

fn main() -> Result<()> {
    measure(|_jars, _host| std::process::exit(0))
}
