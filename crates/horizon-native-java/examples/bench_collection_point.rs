//! Baseline & after benchmark for `HostSession::collection_point()`.
//! Run in agentbox:
//!   cargo run --release --locked -p horizon-native-java --example bench_collection_point
use horizon_native_java::hotspot_api::{Access, HostSession, Routes};
use horizon_native_java::{Host, MethodRef, NativeError, NativeJar, StdHost, Value};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

fn member(owner: &str, name: &str, descriptor: &str) -> MethodRef {
    MethodRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

fn seed_realistic_session(io_path_count: usize, retained_objects: usize) -> (HostSession, Value) {
    let mut routes = Routes::default();
    let spec = "net/neoforged/neoforge/common/ModConfigSpec";
    let builder = format!("{spec}$Builder");
    let new_builder = routes
        .bind(Access::Constructor, member(&builder, "<init>", "()V"))
        .unwrap();
    let comment = routes
        .bind(
            Access::Virtual,
            member(
                &builder,
                "comment",
                &format!("(Ljava/lang/String;)L{builder};"),
            ),
        )
        .unwrap();
    let build = routes
        .bind(
            Access::Virtual,
            member(&builder, "build", &format!("()L{spec};")),
        )
        .unwrap();
    let _is_loaded = routes
        .bind(Access::Virtual, member(spec, "isLoaded", "()Z"))
        .unwrap();
    let routes = Arc::new(routes);

    let mut host = StdHost::new();
    // Seed realistic persistent class state (300 statics, 200 initialized classes).
    let mut statics = BTreeMap::new();
    let mut inits = std::collections::BTreeSet::new();
    for i in 0..300 {
        statics.insert(
            format!("com/example/Mod{i}#INSTANCE Ljava/lang/Object;"),
            Value::Ref(Some(format!("com/example/Mod{i}#0"))),
        );
    }
    for i in 0..200 {
        inits.insert(format!("com/example/Mod{i}"));
    }
    host.store_persistent_class_state(statics, inits).unwrap();

    // Seed realistic virtual filesystem (config dirs, 40 files).
    let (mut paths, mut files, mut bytes, mut dirs) = host.persistent_io_state();
    dirs.insert("/horizon/game/config".into());
    for i in 0..20 {
        dirs.insert(format!("/horizon/game/config/mod_{i}"));
    }
    for i in 0..40 {
        let p = format!("/horizon/game/config/mod_{i}.toml");
        let text = format!("# config for mod {i}\nenabled = true\n");
        files.insert(p.clone(), text.clone());
        bytes.insert(p, text.into_bytes());
    }
    paths.insert(
        "?unknown-file:/horizon/game/logs/latest.log".into(),
        "/horizon/game/logs/latest.log".into(),
    );
    host.store_persistent_io_state(paths, files, bytes, dirs)
        .unwrap();

    let mut session = HostSession::new(NativeJar::default(), host, routes);

    // Seed real retained java/io/File objects so io_paths stays live across GC, plus
    // ~3,400 retained specs/builders (~3,700 retained objects total, like a 188-jar pack).
    let file_init = member("java/io/File", "<init>", "(Ljava/lang/String;)V");
    let mut primary_spec = Value::Void;
    {
        let mut ctx = session.enter();
        for i in 0..io_path_count {
            let f = ctx.allocate("java/io/File").unwrap();
            let p = Value::Ref(Some(format!("config/mod_{i}.toml")));
            ctx.call_member(Access::Constructor, file_init.clone(), Some(&f), &[p])
                .unwrap();
            ctx.retain(&f);
        }
        for i in 0..retained_objects {
            let b = ctx.call(new_builder, None, &[]).unwrap();
            let s = ctx.call(build, Some(&b), &[]).unwrap();
            ctx.retain(&s);
            if i == 0 {
                primary_spec = s;
            }
        }
        // Also seed 3,000 retained small objects/fields to mirror a 188-jar pack (~3,700 retained).
        for i in 0..3_000 {
            let b = ctx.call(new_builder, None, &[]).unwrap();
            let _ = ctx
                .call(comment, Some(&b), &[Value::Ref(Some(format!("cfg-{i}")))])
                .unwrap();
            ctx.retain(&b);
        }
    }
    session.collection_point().unwrap();
    let live_io_paths = session.host().unwrap().persistent_io_state().0.len();
    assert!(
        live_io_paths >= io_path_count,
        "expected >= {io_path_count} live io_paths, got {live_io_paths}"
    );
    (session, primary_spec)
}

fn bench_quiet(io_paths: usize, retained: usize, ticks: usize) -> Result<f64, NativeError> {
    let (mut session, spec) = seed_realistic_session(io_paths, retained);
    let is_loaded = session.routes().get(3).unwrap();
    // Warmup
    for _ in 0..200 {
        let _ = black_box(session.enter().call(is_loaded, Some(&spec), &[])?);
        session.collection_point()?;
    }
    let mut cp_ns: u128 = 0;
    for _ in 0..ticks {
        let _ = black_box(session.enter().call(is_loaded, Some(&spec), &[])?);
        let t0 = Instant::now();
        session.collection_point()?;
        cp_ns += t0.elapsed().as_nanos();
    }
    Ok(cp_ns as f64 / (ticks as f64) / 1000.0)
}

fn bench_busy(
    io_paths: usize,
    retained: usize,
    ticks: usize,
) -> Result<(f64, usize, usize, usize), NativeError> {
    let (mut session, _spec) = seed_realistic_session(io_paths, retained);
    let new_builder = session.routes().get(0).unwrap();
    let comment = session.routes().get(1).unwrap();
    let out_cls = "java/io/FileOutputStream";
    let open_m = member(out_cls, "<init>", "(Ljava/lang/String;)V");
    let write_m = member(out_cls, "write", "(I)V");
    let close_m = member(out_cls, "close", "()V");
    let path_val = Value::Ref(Some("config/tick_scratch.bin".into()));

    // Warmup
    for tick in 0..200usize {
        {
            let mut ctx = session.enter();
            let b = ctx.call(new_builder, None, &[])?;
            ctx.retain(&b);
            let _ = ctx.call(comment, Some(&b), &[Value::Ref(Some("w".into()))])?;
            let _arr = ctx.array("[I", vec![Value::Int(tick as i32)])?;
            ctx.release(&b);
        }
        session.collection_point()?;
    }

    let mut cp_ns: u128 = 0;
    for tick in 0..ticks {
        {
            let mut ctx = session.enter();
            // Allocate objects & arrays, retain and release handles.
            let b = ctx.call(new_builder, None, &[])?;
            ctx.retain(&b);
            let _ = ctx.call(comment, Some(&b), &[Value::Ref(Some("tick".into()))])?;
            let _a1 = ctx.array("[I", vec![Value::Int(tick as i32), Value::Int(1)])?;
            let _a2 = ctx.array("[B", vec![Value::Int(7)])?;
            ctx.release(&b);

            // Every 10th tick: mutate virtual I/O + streams.
            if tick % 10 == 0 {
                let out = ctx.allocate(out_cls)?;
                ctx.retain(&out);
                ctx.call_member(
                    Access::Constructor,
                    open_m.clone(),
                    Some(&out),
                    std::slice::from_ref(&path_val),
                )?;
                ctx.call_member(
                    Access::Virtual,
                    write_m.clone(),
                    Some(&out),
                    &[Value::Int((tick & 0x7f) as i32)],
                )?;
                ctx.call_member(Access::Virtual, close_m.clone(), Some(&out), &[])?;
                ctx.forget_stream(&out);
                ctx.release(&out);
            }
        }
        let t0 = Instant::now();
        session.collection_point()?;
        cp_ns += t0.elapsed().as_nanos();
    }

    let host = session.host().unwrap();
    let retained_after = host.retained_count();
    let freed_ranges = host.freed_object_ranges();
    let collections = host.collection_count();
    Ok((
        cp_ns as f64 / (ticks as f64) / 1000.0,
        retained_after,
        freed_ranges,
        collections,
    ))
}

fn main() -> Result<(), NativeError> {
    println!("=== HostSession::collection_point() benchmark ===");
    for &io_paths in &[50usize, 200, 500, 1000] {
        let q = bench_quiet(io_paths, 400, 2_000)?;
        let (b, ret, freed, colls) = bench_busy(io_paths, 400, 2_000)?;
        println!(
            "io_paths={io_paths:4} | quiet={q:7.2} us/tick | busy={b:7.2} us/tick (retained={ret}, freed_ranges={freed}, collections={colls})"
        );
    }
    Ok(())
}
