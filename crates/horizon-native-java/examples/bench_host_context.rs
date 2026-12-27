//! Run with `cargo run --profile fast -p horizon-native-java --example bench_host_context`.
use horizon_native_java::hotspot_api::{
    Access, HostContext, HostSession, RouteId, Routes, with_host_context,
};
use horizon_native_java::{MethodRef, NativeError, NativeJar, StdHost, Value, callback_test_token};
use std::{hint::black_box, time::Instant};

fn measure(
    ctx: &mut HostContext<'_, '_>,
    id: RouteId,
    label: &str,
    receiver: Option<&Value>,
    args: &[Value],
) -> Result<(), NativeError> {
    measure_calls(label, || {
        ctx.call(black_box(id), black_box(receiver), black_box(args))
    })
}

fn measure_calls(
    label: &str,
    mut call: impl FnMut() -> Result<Value, NativeError>,
) -> Result<(), NativeError> {
    const CALLS: u32 = 100_000;
    for _ in 0..1_000 {
        black_box(call()?);
    }
    let start = Instant::now();
    for _ in 0..CALLS {
        black_box(call()?);
    }
    println!(
        "{label}: {:.1} ns/call",
        start.elapsed().as_secs_f64() * 1e9 / f64::from(CALLS)
    );
    Ok(())
}

fn main() -> Result<(), NativeError> {
    let mut routes = Routes::default();
    let mut bind = |access, owner: &str, name: &str, desc: &str| {
        routes.bind(
            access,
            MethodRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: desc.into(),
            },
        )
    };
    let spec = "net/neoforged/neoforge/common/ModConfigSpec";
    let builder = format!("{spec}$Builder");
    let new = bind(Access::Constructor, &builder, "<init>", "()V")?;
    let build = bind(Access::Virtual, &builder, "build", &format!("()L{spec};"))?;
    let loaded = bind(Access::Virtual, spec, "isLoaded", "()Z")?;
    let component = bind(
        Access::Static,
        "net/minecraft/core/component/DataComponentType",
        "builder",
        "()Lnet/minecraft/core/component/DataComponentType$Builder;",
    )?;
    let codec = bind(
        Access::Static,
        "net/minecraft/network/codec/ByteBufCodecs",
        "stringUtf8",
        "(I)Lnet/minecraft/network/codec/StreamCodec;",
    )?;
    let from_enum = bind(
        Access::Static,
        "net/minecraft/util/StringRepresentable",
        "fromEnum",
        "(Ljava/util/function/Supplier;)Lnet/minecraft/util/StringRepresentable$EnumCodec;",
    )?;
    let shapes = "net/minecraft/world/phys/shapes/Shapes";
    let shape = "Lnet/minecraft/world/phys/shapes/VoxelShape;";
    let empty = bind(Access::Static, shapes, "empty", &format!("(){shape}"))?;
    let or = bind(
        Access::Static,
        shapes,
        "or",
        &format!("({shape}[{shape}){shape}"),
    )?;
    // The spike's own member, through the general instruction path.
    let identifier = bind(
        Access::Static,
        "net/minecraft/resources/Identifier",
        "fromNamespaceAndPath",
        "(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
    )?;
    let jar = NativeJar::default();
    let mut host = StdHost::new().with_strict_unknown_host_calls();
    with_host_context(&jar, &mut host, &routes, |ctx| {
        let builder = ctx.call(new, None, &[])?;
        let spec = ctx.call(build, Some(&builder), &[])?;
        let empty = ctx.call(empty, None, &[])?;
        let rest = ctx.array(&format!("[{shape}"), Vec::new())?;
        measure(ctx, component, "DataComponentType.builder", None, &[])?;
        measure(
            ctx,
            codec,
            "ByteBufCodecs.stringUtf8",
            None,
            &[Value::Int(64)],
        )?;
        measure(ctx, loaded, "ModConfigSpec.isLoaded", Some(&spec), &[])?;
        measure(
            ctx,
            from_enum,
            "StringRepresentable.fromEnum",
            None,
            &[callback_test_token("supplier")],
        )?;
        measure(ctx, or, "Shapes.or", None, &[empty, rest])?;
        measure(
            ctx,
            identifier,
            "Identifier.fromNamespaceAndPath",
            None,
            &[
                Value::Ref(Some("spike".into())),
                Value::Ref(Some("probe".into())),
            ],
        )?;
        assert_eq!(ctx.host().unknown_host_call_count(), 0);
        Ok(Value::Void)
    })?;
    let routes = std::sync::Arc::new(routes);
    let session = std::sync::Mutex::new(HostSession::new(jar, host, routes.clone()));
    let spec = {
        let mut guard = session.lock().unwrap();
        let mut ctx = guard.enter();
        let builder = ctx.call(new, None, &[])?;
        let spec = ctx.call(build, Some(&builder), &[])?;
        ctx.retain(&spec);
        spec
    };
    measure_calls("OwnedSession.isLoaded", || {
        let mut guard = session.lock().unwrap();
        let route = routes.get(black_box(loaded.index())).unwrap();
        guard.enter().call(route, Some(black_box(&spec)), &[])
    })?;
    let mut session = session.into_inner().unwrap();
    session.collection_point()?;
    let mut host = session.finish()?;
    let jar = NativeJar::default();
    measure_calls("ReopenedScope.isLoaded", || {
        with_host_context(&jar, &mut host, &routes, |ctx| {
            ctx.call(black_box(loaded), Some(black_box(&spec)), &[])
        })
    })?;
    host.release(&spec);
    assert_eq!(host.unknown_host_call_count(), 0);
    Ok(())
}
