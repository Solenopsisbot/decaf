//! `CustomData.of(tag)` for a `CompoundTag` the mod built itself and filled with `putInt` only.
//!
//! Naturalist gives its duck bucket a default component this way: `new CompoundTag()`,
//! `putInt("Age", -24000)`, `CustomData.of(tag)`, `Item$Properties.component(..., data)`. The tag's
//! contents are the mod's own (`decaf.rt.CompoundTags`), but `putInt` used to send the tag to the
//! host, which never had them. Both calls counted, and `component` refused the unknown value.
//!
//! In 26.3 `putInt` is `tags.put(key, IntTag.valueOf(value))`, and `of` is
//! `new CustomData(tag.copy())`, where `IntTag.copy()` is the `IntTag` itself. So the data holds
//! the same keys and numbers, and nothing the mod does to the tag later reaches it. The tag does
//! not cross to the host for this and stays known.
//!
//! Both answers need the launch's Mixins to leave those bodies' results as they are
//! (`HostContext::own_tag_ints_open`). `putInt` also needs a number that is the mod's own: a
//! counted call answers a made-up `0` that nothing marks, so once one has answered a number
//! (`StdHost::counted_call_gave_a_number`) a later `putInt` is kept only when the mod's code pushes
//! its key and number as constants, on a tag the same method made (`decaf.rt.TagLiterals`). The
//! number may be `DyeColor.getId()` of a constant the code names there or in the call of that
//! method, as Naturalist's snail shell has it, while `State::dye_ids_open` says that `getId` is
//! answered exactly. `of` a
//! tag that holds such a number must be proven by the same code, to hold exactly what it holds: a
//! `putInt` the mod skipped over that `0` would not be seen here. Both proofs read the mod's
//! bytes as they were defined, after Mixin.
//!
//! Everything else takes its route and counts: an empty tag (the real answer is a new object, the
//! model's is `EMPTY`), a tag with any other entry, one whose contents are unknown, a null. What
//! `component` does with the data is not decided here, and still counts what it leaves out.
use super::*;
use horizon_native_java::{Nbt, NbtCompound};

/// `putInt`'s number in [`COMPOUND_TAG_OPS`].
pub(super) const PUT_INT: jint = 10;
/// `putInt` that is kept only as a proven constant. No row has it.
const PUT_INT_LITERAL: jint = 11;
/// The same, or the proven id of a dye constant. No row has it.
const PUT_INT_PROVEN: jint = 12;
pub(super) const CUSTOM_DATA: &str = "net/minecraft/world/item/component/CustomData";

/// Whether a counted call has answered a number, asked again only when another one counted.
#[derive(Default)]
pub(super) struct Numbers {
    seen: usize,
    counted: bool,
    /// Only calls of mod threads have, so the next launch may still keep the number.
    thread: bool,
    thread_seen: usize,
}

fn custom_data_of(kind: RouteKind, r: &MethodRef) -> bool {
    kind == RouteKind::Static
        && r.owner == CUSTOM_DATA
        && r.name == "of"
        && r.descriptor
            == "(Lnet/minecraft/nbt/CompoundTag;)Lnet/minecraft/world/item/component/CustomData;"
}

impl State {
    /// How `decaf.rt.CompoundTags` may keep an `int` a mod puts in its own tag now: `None` when
    /// it may not.
    pub(super) fn own_tag_int_op(&mut self) -> Result<Option<jint>, Fail> {
        if self.backend.host_only {
            return Ok(None);
        }
        self.ensure_models_bound()?;
        let now = self.backend.host().unknown_host_call_count();
        if !self.own_tag_ints.counted && self.own_tag_ints.seen != now {
            self.own_tag_ints.seen = now;
            self.own_tag_ints.counted = self.backend.host().counted_call_gave_a_number();
        }
        if self.own_tag_ints.counted && self.own_tag_ints.thread_seen != now {
            self.own_tag_ints.thread_seen = now;
            self.own_tag_ints.thread = !self.backend.host().dispatch_call_gave_a_number();
        }
        // Deterministically require bytecode provenance whenever any unjoined mod thread/task
        // exists, so background `Math.random()` never races with dispatch `CompoundTag.putInt`.
        if self.has_unjoined_mod_work() {
            self.own_tag_ints.counted = true;
            self.own_tag_ints.thread = false;
        }
        if !self.backend.model_context().own_tag_ints_open() {
            return Ok(None);
        }
        Ok(Some(if !self.own_tag_ints.counted {
            PUT_INT
        } else if self.dye_ids_open() {
            PUT_INT_PROVEN
        } else {
            PUT_INT_LITERAL
        }))
    }

    /// A `putInt` with this `op` was not kept. One that needs a proof only because of a mod
    /// thread's number is noted: the next launch may keep it.
    pub(super) fn own_tag_int_left(&mut self, op: jint) -> Result<(), Fail> {
        if matches!(op, PUT_INT_LITERAL | PUT_INT_PROVEN) && self.own_tag_ints.thread {
            launch_notes::lost_to_a_thread(
                "net/minecraft/nbt/CompoundTag#putInt(Ljava/lang/String;I)V",
                &self.thread_event,
            );
        }
        Ok(())
    }

    /// `None` leaves the call to the host, which counts it.
    pub(super) fn own_custom_data_answer<'l>(
        &mut self,
        env: &mut JNIEnv<'l>,
        route: &Route,
        recv: &JObject,
        args: Option<&JObjectArray>,
    ) -> Result<Option<Produced<'l>>, Fail> {
        if !custom_data_of(route.kind, &route.member) || !recv.is_null() || self.backend.host_only {
            return Ok(None);
        }
        let Some(args) = args.filter(|a| !a.is_null()) else {
            return Ok(None);
        };
        if env.get_array_length(args)? != 1 || !self.backend.model_context().own_tag_ints_open() {
            return Ok(None);
        }
        let dye_ids = self.dye_ids_open();
        let tag = env.get_object_array_element(args, 0)?;
        let entries: JObjectArray = env
            .call_static_method(
                COMPOUND_TAGS_RUNTIME,
                "ints",
                "(Ljava/lang/Object;Z)[Ljava/lang/Object;",
                &[JValue::Object(&tag), JValue::Bool(dye_ids.into())],
            )?
            .l()?
            .into();
        env.delete_local_ref(tag)?;
        if entries.is_null() {
            return Ok(None);
        }
        let mut data = NbtCompound::new();
        for index in (0..env.get_array_length(&entries)?).step_by(2) {
            let key = JString::from(env.get_object_array_element(&entries, index)?);
            let number = env.get_object_array_element(&entries, index + 1)?;
            // The model's keys are UTF-8. A key that is not stays the host's to count.
            let Ok(name) = string_value(env, &key) else {
                return Ok(None);
            };
            let value = env.call_method(&number, "intValue", "()I", &[])?.i()?;
            data.insert(name, Nbt::Int(value));
            env.delete_local_ref(key)?;
            env.delete_local_ref(number)?;
        }
        env.delete_local_ref(entries)?;
        let Some(answer) = self.backend.host().new_own_custom_data(data) else {
            return Ok(None);
        };
        self.backend.host_calls += 1;
        Ok(Some(Produced::Value(answer, Arc::clone(&route.result))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proof_ops_are_the_runtimes_and_no_routes() {
        let source = include_str!("../../java/decaf/rt/CompoundTags.java");
        for (name, op) in [
            ("PUT_INT_LITERAL", PUT_INT_LITERAL),
            ("PUT_INT_PROVEN", PUT_INT_PROVEN),
        ] {
            let line = format!("static final int {name} = {op};");
            assert!(source.contains(&line), "{line}");
            assert!(COMPOUND_TAG_OPS.iter().all(|row| row.2 != op));
        }
    }

    /// `TagLiterals` reads an id as the constant's place in its list.
    #[test]
    fn the_proofs_dyes_are_in_id_order() {
        let source = include_str!("../../java/decaf/rt/TagLiterals.java");
        let (_, list) = source.split_once("DYES = List.of(").unwrap();
        let (list, _) = list.split_once(");").unwrap();
        let listed: Vec<_> = list
            .split(',')
            .map(|name| name.trim().trim_matches('"'))
            .collect();
        let dyes: Vec<_> = StdHost::DYE_COMPONENTS.iter().map(|d| d.0).collect();
        assert_eq!(listed, dyes);
    }

    #[test]
    fn only_the_static_factory_is_answered() {
        let of = |owner: &str, name: &str, descriptor: &str| MethodRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let descriptor =
            "(Lnet/minecraft/nbt/CompoundTag;)Lnet/minecraft/world/item/component/CustomData;";
        assert!(custom_data_of(
            RouteKind::Static,
            &of(CUSTOM_DATA, "of", descriptor)
        ));
        for (kind, r) in [
            (RouteKind::Virtual, of(CUSTOM_DATA, "of", descriptor)),
            (RouteKind::Static, of("demo/CustomData", "of", descriptor)),
            (RouteKind::Static, of(CUSTOM_DATA, "copy", descriptor)),
            (RouteKind::Static, of(CUSTOM_DATA, "of", "()V")),
        ] {
            assert!(!custom_data_of(kind, &r), "{r:?}");
        }
    }

    #[test]
    fn b2_unjoined_background_math_random_is_deterministic_regardless_of_timing() {
        use crate::threads_test_support as rt;
        use crate::vm::{Vm, VmConfig};
        use jni::objects::JValue;
        use std::process::Command;

        if std::env::var_os("DECAF_B2_RANDOM_CHILD").is_none() {
            let name = format!(
                "{}::b2_unjoined_background_math_random_is_deterministic_regardless_of_timing",
                module_path!().split_once("::").unwrap().1
            );
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &name, "--nocapture"])
                .env("DECAF_B2_RANDOM_CHILD", "1")
                .env("DECAF_SPIKE_FACTS", "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "stdout:\n{stdout}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        const PROBE: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
import java.util.concurrent.*;
public final class B2RandomProbe {
    public static volatile double sink;
    public static CountDownLatch go;
    public static CountDownLatch ran;
    public static Thread spawnedThread;
    public static CompletableFuture<?> spawnedFuture;
    public static void startUnjoinedThread(String jar, String facts, boolean releaseBeforeReturn) throws Throwable {
        Driver.open(new String[]{jar}, facts);
        go = new CountDownLatch(1);
        ran = new CountDownLatch(1);
        spawnedThread = null;
        spawnedFuture = null;
        ModThreads.pushDispatchOrigin("cicada", "main");
        try {
            Class<?> mod = Class.forName("mod.BgRandom", true, Driver.loader);
            spawnedThread = (Thread) mod.getMethod("spawnThread", CountDownLatch.class, CountDownLatch.class)
                    .invoke(null, go, ran);
        } finally {
            ModThreads.popDispatchOrigin();
        }
        if (releaseBeforeReturn) {
            go.countDown();
            if (!ran.await(5, TimeUnit.SECONDS)) throw new AssertionError("worker did not run");
        }
    }
    public static void startUnjoinedAsync(String jar, String facts, boolean releaseBeforeReturn) throws Throwable {
        Driver.open(new String[]{jar}, facts);
        go = new CountDownLatch(1);
        ran = new CountDownLatch(1);
        spawnedThread = null;
        spawnedFuture = null;
        ModThreads.pushDispatchOrigin("cicada", "main");
        try {
            Class<?> mod = Class.forName("mod.BgRandom", true, Driver.loader);
            spawnedFuture = (CompletableFuture<?>) mod.getMethod("spawnAsync", CountDownLatch.class, CountDownLatch.class)
                    .invoke(null, go, ran);
        } finally {
            ModThreads.popDispatchOrigin();
        }
        if (releaseBeforeReturn) {
            go.countDown();
            if (!ran.await(5, TimeUnit.SECONDS)) throw new AssertionError("async worker did not run");
        }
    }
    public static void releaseAndDrain() throws Throwable {
        if (go != null) go.countDown();
        if (ran != null && !ran.await(5, TimeUnit.SECONDS)) throw new AssertionError("drain timeout");
        Class<?> mod = Class.forName("mod.BgRandom", true, Driver.loader);
        if (spawnedThread != null) mod.getMethod("joinThread", Thread.class).invoke(null, spawnedThread);
        if (spawnedFuture != null) mod.getMethod("joinFuture", CompletableFuture.class).invoke(null, spawnedFuture);
    }
}"#;
        const MOD: &str = r#"package mod;
import java.util.concurrent.*;
public class BgRandom {
    public static volatile double sink;
    public static Thread spawnThread(CountDownLatch go, CountDownLatch ran) {
        Thread t = new Thread(() -> {
            try { go.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
            sink = Math.random();
            ran.countDown();
        });
        t.start();
        return t;
    }
    public static CompletableFuture<Void> spawnAsync(CountDownLatch go, CountDownLatch ran) {
        ExecutorService pool = Executors.newSingleThreadExecutor();
        CompletableFuture<Void> f = CompletableFuture.runAsync(() -> {
            try { go.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
            sink = Math.random();
            ran.countDown();
        }, pool);
        pool.shutdown();
        return f;
    }
    public static void joinThread(Thread t) throws InterruptedException { t.join(); }
    public static void joinFuture(CompletableFuture<?> f) throws Exception { f.get(); }
}"#;

        let tmp = tempfile::tempdir().unwrap();
        let classes = rt::compile_runtime_with_probe(
            tmp.path(),
            "decaf/rt/sandbox/B2RandomProbe.java",
            PROBE,
        );
        let mod_src = tmp.path().join("mod_src");
        let mod_out = tmp.path().join("mod_out");
        std::fs::create_dir_all(mod_src.join("mod")).unwrap();
        std::fs::create_dir_all(&mod_out).unwrap();
        let java_file = mod_src.join("mod/BgRandom.java");
        std::fs::write(&java_file, MOD).unwrap();
        let javac = std::env::var("JAVA_HOME")
            .map(|h| std::path::PathBuf::from(h).join("bin/javac"))
            .unwrap_or_else(|_| std::path::PathBuf::from("javac"));
        let st = Command::new(javac)
            .args(["-d", mod_out.to_str().unwrap(), java_file.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(st.success(), "javac BgRandom failed");
        let jar = tmp.path().join("bg_random.jar");
        {
            use std::io::Write as _;
            let file = std::fs::File::create(&jar).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("fabric.mod.json", opts).unwrap();
            zw.write_all(br#"{"schemaVersion":1,"id":"cicada","version":"1.0"}"#)
                .unwrap();
            let bytes = std::fs::read(mod_out.join("mod/BgRandom.class")).unwrap();
            zw.start_file("mod/BgRandom.class", opts).unwrap();
            zw.write_all(&bytes).unwrap();
            zw.finish().unwrap();
        }
        let facts_path = tmp.path().join("facts.txt");
        std::fs::write(&facts_path, "").unwrap();

        let vm = Vm::create(&VmConfig::from_env(classes.to_str().unwrap()).unwrap()).unwrap();
        let mut att = vm.attach().unwrap();
        let mut env = unsafe { att.raw_env() };
        rt::register_sandbox(&mut env).unwrap();

        let run_case = |env: &mut JNIEnv<'_>,
                        method: &str,
                        release_before: bool|
         -> (Option<jint>, serde_json::Value) {
            rt::scope(env, |env| {
                let _session = rt::try_install_empty()?;
                let session_id = rt::active_session_id();
                let j_jar = env.new_string(jar.to_str().unwrap()).unwrap();
                let j_facts = env.new_string(facts_path.to_str().unwrap()).unwrap();
                env.call_static_method(
                    "decaf/rt/sandbox/B2RandomProbe",
                    method,
                    "(Ljava/lang/String;Ljava/lang/String;Z)V",
                    &[
                        JValue::Object(&j_jar),
                        JValue::Object(&j_facts),
                        JValue::Bool(u8::from(release_before)),
                    ],
                )
                .map_err(|_| rt::java_error(env))?;
                let op = with(|s| s.own_tag_int_op()).unwrap();
                if let Some(op_code) = op {
                    with(|s| s.own_tag_int_left(op_code)).unwrap();
                }
                let (_, timing) = with(|s| launch_notes::report(s));
                env.call_static_method(
                    "decaf/rt/sandbox/B2RandomProbe",
                    "releaseAndDrain",
                    "()V",
                    &[],
                )
                .map_err(|_| rt::java_error(env))?;
                let _ = rt::finish_window(env);
                let _ = rt::close_empty_session()?;
                rt::teardown_threads(env, session_id, false)?;
                Ok((op, timing))
            })
            .unwrap()
        };

        for method in ["startUnjoinedThread", "startUnjoinedAsync"] {
            let (op_fast, timing_fast) = run_case(&mut env, method, true);
            let (op_slow, timing_slow) = run_case(&mut env, method, false);
            assert_eq!(
                op_fast, op_slow,
                "Driver B2 ({method}): unjoined background Math.random() must not race with own_tag_int_op (fast={op_fast:?}, slow={op_slow:?})"
            );
            assert_eq!(
                timing_fast, timing_slow,
                "Driver B2 ({method}): timing_dependent must not differ between fast and slow background thread"
            );
            assert_ne!(
                op_slow,
                Some(PUT_INT),
                "Driver B2 ({method}): unjoined worker must deterministically require proven tag literals"
            );
        }
    }
}
