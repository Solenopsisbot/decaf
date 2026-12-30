//! A Java-supplied tab constant carries identity only. Static queries retain
//! their ordinary host policy, including unsupported-call accounting.
use super::*;
use crate::vm::{Vm, VmConfig};
use std::process::Command;

const DYE: &str = "net/minecraft/world/item/DyeColor";
const ROW: &str = "net/minecraft/world/item/CreativeModeTab$Row";
const TYPE: &str = "net/minecraft/world/item/CreativeModeTab$Type";

#[test]
fn matching_names_and_a_forged_facts_header_give_no_authority() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("facts.txt");
    std::fs::write(
        &path,
        format!(
            "# decaf-shims 1 c7d02f8d9c00c8cf17c54e7efd5bc67dc18f331bb140c76a0ae6fe20b8ec44cd\n\
         C 0x4011 {ROW} java/lang/Enum - known\nE {ROW} TOP 0\nF 0x4019 {ROW} TOP L{ROW}; known\n"
        ),
    )
    .unwrap();
    let mut state = State::new(StdHost::new(), Facts::read(path.to_str().unwrap()).unwrap());
    let desc = format!("L{ROW};");
    assert!(state.routes.fact_static_field(ROW, "TOP", &desc));
    assert!(
        !state
            .routes
            .fact_static_field(ROW, "TOP", "Ljava/lang/Object;")
    );
    assert!(!state.constructor_constant_declared(ROW, "TOP"));
    assert!(!state.constructor_constant_declared(TYPE, "CATEGORY"));
    state
        .routes
        .link(RouteSpec {
            kind: RouteKind::StaticField,
            member: MethodRef {
                owner: TYPE.into(),
                name: "CATEGORY".into(),
                descriptor: format!("L{TYPE};"),
            },
        })
        .unwrap();
    assert!(
        !state
            .routes
            .fact_static_field(TYPE, "CATEGORY", &format!("L{TYPE};"))
    );
}

#[test]
#[ignore = "requires production Fabric shims (DECAF_MODMETA_SHIMS) generated from game jars"]
fn live_tab_singletons_keep_identity_across_the_bridge() {
    let (Ok(shims), Ok(cp)) = (
        std::env::var("DECAF_MODMETA_SHIMS"),
        std::env::var("DECAF_FABRIC_CP"),
    ) else {
        crate::test_skip::skip_missing(
            "live_tab_singletons_keep_identity_across_the_bridge",
            "needs DECAF_MODMETA_SHIMS and DECAF_FABRIC_CP",
            &["DECAF_REQUIRE_MODMETA"],
        );
        return;
    };
    if std::env::var_os("DECAF_TAB_ENUM_CHILD").is_none() {
        let name = format!(
            "{}::live_tab_singletons_keep_identity_across_the_bridge",
            module_path!().split_once("::").unwrap().1
        );
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--include-ignored", "--nocapture"])
            .env("DECAF_TAB_ENUM_CHILD", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let facts = Facts::read(&format!("{shims}/facts.txt")).unwrap();
    assert!(facts.pinned_fabric_surface());
    let cp = std::iter::once(format!("{shims}/shims.jar"))
        .chain(
            cp.split(':')
                .filter(|p| !p.is_empty() && !p.ends_with("shims-fabric.jar"))
                .map(str::to_owned),
        )
        .collect::<Vec<_>>()
        .join(":");
    let vm = Vm::create(&VmConfig::from_env(&cp).unwrap()).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference stays inside this test attachment.
    let mut env = unsafe { attachment.raw_env() };
    let result = scope(&mut env, |env| {
        crate::sandbox::register(env)?;
        let _session = install(State::try_new(StdHost::with_counted_history(), facts)?);
        with(|state| {
            assert!(!state.constructor_constant_declared(ROW, "CATEGORY"));
            assert!(!state.constructor_constant_declared(TYPE, "TOP"));
            assert!(!state.constructor_constant_declared("net/minecraft/core/Direction", "UP"));
            let installed = std::mem::take(&mut state.routes);
            assert!(!state.constructor_constant_declared(ROW, "TOP"));
            state.routes = installed;
        });
        for (owner, name) in [
            (ROW, "TOP"),
            (TYPE, "CATEGORY"),
            (DYE, "WHITE"),
            (DYE, "LIGHT_BLUE"),
            (DYE, "BLACK"),
        ] {
            let descriptor = format!("L{owner};");
            let original = env
                .get_static_field(owner, name, &descriptor)
                .unwrap()
                .l()
                .unwrap();
            let value = retrying(env, |s, e| s.decode_value(e, &original, &descriptor)).unwrap();
            assert!(java_allocated(&value));
            let again = retrying(env, |s, e| s.decode_value(e, &original, &descriptor)).unwrap();
            assert!(same_constant(&value, &again));
            let returned =
                retrying(env, |s, e| s.encode_value(e, value.clone(), &descriptor)).unwrap();
            assert!(env.is_same_object(&original, &returned).unwrap());
            assert!(matches!(
                retrying(env, |s, e| s.encode_value(
                    e,
                    value.clone(),
                    "Ljava/lang/String;"
                )),
                Err(Fail::Refuse(_))
            ));
            let wrong = env.new_string(name).unwrap();
            assert!(matches!(
                retrying(env, |s, e| s
                    .live_constructor_constant(e, &wrong, owner, name)),
                Err(Fail::Refuse(_))
            ));
            // Losing the original Java handle must never turn a known class
            // name into permission to synthesize another enum object.
            with(|s| {
                let id = s.handles.id(&value).unwrap();
                assert!(s.handles.java_origin(id));
                let released = s.handles.remove(id).unwrap();
                s.backend.host().release(&released);
                s.handle_released(id);
                assert!(matches!(
                    s.encode_value(env, released, &descriptor),
                    Err(Fail::Refuse(reason)) if reason == "Java-origin object is no longer live"
                ));
            });
        }
        assert_eq!(with(|s| s.unknown_count()), 0);
        // A host lookup cannot turn a text name into the object that just crossed.
        let unknown = with(|s| s.enum_constant(ROW, "TOP")).unwrap();
        assert!(placeholder_call(&unknown).is_some());
        assert_eq!(with(|s| s.unknown_count()), 1);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the only attachment is gone.
    unsafe { vm.destroy() }.unwrap();
    result.unwrap();
}
