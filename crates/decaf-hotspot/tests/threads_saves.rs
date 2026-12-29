//! Ordered worker writes (docs/hotspot/threads.md §7.2, rule E3's exception), through real
//! rewritten mod code. Every mode has its own session. The last one poisons this private VM.
use decaf_hotspot::threads_test_support as rt;
use decaf_hotspot::vm::{Vm, VmConfig};
use jni::objects::JValue;
use std::{fs, process::Command, time::Duration};

const DRIVER: &str = r#"package decaf.rt.sandbox;
import decaf.rt.Driver;
public class Saves {
    public static void open(String jar, String facts) throws Throwable {
        Driver.open(new String[]{jar}, facts);
    }
    static Class<?> mod;
    public static void run(int mode) throws Throwable {
        ModThreads.pushDispatchOrigin("fixture", "main");
        try {
            mod = Class.forName("mod.Saver", true, Driver.loader);
            // As `Entrypoints.open` has Mixin's selection. Mode 28 has the same calls outside it.
            if (mode >= 25 && mode <= 29 && mode != 28) ModThreads.openSelection();
            mod.getMethod("run", int.class).invoke(null, mode);
            // Check the exception in the harness. The mod's own call to
            // NoSuchFileException.getMessage would itself be counted.
            if (mode == 32 || mode == 33 || mode == 36 || mode == 40) {
                Throwable absent = (Throwable) mod.getField("observed").get(null);
                String expected = "saves/a.properties" + (mode == 40 ? "/child" : "");
                if (!expected.equals(absent.getMessage())) throw new AssertionError(absent);
            }
            if (mode >= 25 && mode <= 29) {
                ModThreads.closeSelection();
                mod.getMethod("selected", int.class).invoke(null, mode);
            }
        } catch (java.lang.reflect.InvocationTargetException e) {
            throw e.getCause();
        } finally { ModThreads.popDispatchOrigin(); }
    }
    /** After the session closed: let the worker use the stream it still holds. */
    public static void late() throws Throwable {
        ((java.util.concurrent.CountDownLatch) mod.getField("late").get(null)).countDown();
        Thread holder = (Thread) mod.getField("holder").get(null);
        holder.join(5000);
        if (holder.isAlive()) throw new AssertionError("the late write hangs");
        if (mod.getField("failure").get(null) == null) throw new AssertionError("a late write was answered");
    }
}"#;

const MOD: &str = r#"package mod;
import java.io.BufferedReader;
import java.io.File;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.concurrent.*;

public class Saver {
    static final Path DIR = Path.of("saves");
    static final Path A = DIR.resolve("a.properties");
    static final Path B = DIR.resolve("b.properties");
    static final Path RACE = Path.of("config/race");
    static volatile boolean done;
    static volatile String result;
    public static volatile Throwable failure;
    public static final CountDownLatch late = new CountDownLatch(1);
    public static volatile Thread holder;

    static void check(boolean value) { if (!value) throw new AssertionError(); }

    // Max Henkel's configbuilder: CommentedPropertyConfig.saveSync.
    static void save(Path path, String text) {
        try {
            Files.createDirectories(path.getParent());
            try (OutputStream out = Files.newOutputStream(path, StandardOpenOption.CREATE,
                    StandardOpenOption.SYNC, StandardOpenOption.TRUNCATE_EXISTING)) {
                out.write(text.getBytes(StandardCharsets.UTF_8));
                out.flush();
            }
        } catch (Throwable t) { failure = t; }
    }
    static Thread saver(Path path, String text, CountDownLatch go) {
        Thread t = new Thread(() -> {
            try { go.await(); } catch (InterruptedException e) { throw new AssertionError(e); }
            save(path, text);
            done = true;
        });
        t.start();
        return t;
    }
    // No happens-before edge Decaf knows of.
    static void waitUntilDone() { while (!done) Thread.onSpinWait(); }

    static void look(int race) throws Exception {
        switch (race) {
            case 0 -> Files.exists(A);
            case 1 -> Files.exists(DIR);
            case 2 -> new File("saves").list();
            case 3 -> {
                try { Files.readString(A); } catch (NoSuchFileException missing) {}
            }
            case 4 -> save(A, "dispatch");
            case 5 -> Files.writeString(A, "dispatch");
            default -> throw new AssertionError();
        }
    }
    static void race(int race, boolean workerFirst) throws Exception {
        if (race >= 4) Files.createDirectories(DIR);
        CountDownLatch go = new CountDownLatch(1);
        Thread t = saver(A, "worker", go);
        if (workerFirst) {
            go.countDown();
            waitUntilDone();
            check(failure == null);
            // An unknown array or string cannot even cross the bridge. A refused read
            // still has to leave the conflict and the underlying count below.
            if (race == 2 || race == 3) {
                Throwable caught = null;
                try { look(race); } catch (Throwable e) { caught = e; }
                check(caught != null && caught.getClass().getName().equals("decaf.rt.Refused"));
            } else look(race);
        } else {
            look(race);
            check(failure == null);
            go.countDown();
        }
        t.join();
        // The worker's own open was counted, so its stream was never real.
        check(workerFirst || failure != null);
    }

    public static NoSuchFileException observed;
    static boolean missingAttributes(Path path, LinkOption... options) throws Exception {
        try {
            Files.readAttributes(path, java.nio.file.attribute.BasicFileAttributes.class, options);
            return false; // The counted placeholder. Do not use it.
        } catch (NoSuchFileException absent) {
            observed = absent;
            return true;
        }
    }
    static void attributes(int mode) throws Exception {
        Files.createDirectories(DIR);
        if (mode == 37) {
            Thread worker = new Thread(() -> {
                try { check(!missingAttributes(A)); } catch (Throwable e) { failure = e; }
            });
            worker.start();
            worker.join();
            check(failure == null);
            return;
        }
        if (mode == 36) check(missingAttributes(A)); // Ordered before start.
        if (mode == 38 || mode == 39) save(A, "existing");
        // Creating a file at A doesn't create its child. JDK 25's basic view maps
        // ENOTDIR to ENOENT, but we still decline below a known regular file.
        Path path = mode >= 40 ? A.resolve("child") : A;
        CountDownLatch go = new CountDownLatch(1);
        Thread worker = saver(mode == 32 ? B : A, "worker", go);
        try {
            if (mode == 34 || mode == 35 || mode == 39 || mode == 41) {
                go.countDown();
                if (mode == 35) worker.join();
                else waitUntilDone();
                check(failure == null);
            }
            if (mode != 36) {
                boolean absent = mode == 32 || mode == 33 || mode == 40;
                check(missingAttributes(path, LinkOption.NOFOLLOW_LINKS) == absent);
                if (mode == 32) check(missingAttributes(path));
            }
        } finally {
            go.countDown();
            worker.join();
        }
        if (mode == 33) check(failure != null);
        if (mode == 32 || mode == 36 || mode == 40) {
            check(failure == null && "worker".equals(Files.readString(mode == 32 ? B : A)));
        }
    }

    static void joined() throws Exception {
        CountDownLatch go = new CountDownLatch(0);
        saver(A, "one", go).join();
        check(failure == null && Files.exists(DIR) && Files.exists(A));
        check("one".equals(Files.readString(A)));
        saver(A, "two", go).join();
        saver(B, "three", go).join();
        check(failure == null && "two".equals(Files.readString(A)));
        check("three".equals(Files.readString(B)));
    }
    static void siblings() throws Exception {
        check(!Files.exists(A));
        Thread t = saver(A, "one", new CountDownLatch(0));
        waitUntilDone();
        // Both create the folder. Neither relies on the other's.
        save(B, "two");
        check(failure == null && !Files.exists(DIR.resolve("c.properties")));
        check("two".equals(Files.readString(B)));
        t.join();
        check("one".equals(Files.readString(A)));
    }
    static Callable<Void> saving(Path path, String text) {
        return () -> { save(path, text); return null; };
    }
    static void voicechat() throws Exception {
        ExecutorService pool = Executors.newSingleThreadExecutor();
        check(!Files.exists(A));
        Future<Void> a = pool.submit(saving(A, "one"));
        check(!Files.exists(B));
        Future<Void> b = pool.submit(saving(B, "two"));
        check(!Files.exists(DIR.resolve("c.properties")));
        // The second save, and with it the first.
        Future<Void> again = pool.submit(saving(A, "three"));
        again.get();
        check(failure == null && "three".equals(Files.readString(A)));
        check("two".equals(Files.readString(B)));
        a.get();
        b.get();
        pool.shutdown();
    }
    static void twice(ExecutorService pool) throws Exception {
        Future<Void> first = pool.submit(saving(A, "one"));
        Future<Void> second = pool.submit(saving(A, "two"));
        first.get();
        second.get();
        check(failure != null);
        pool.shutdown();
    }
    static void unorderedSubmitters() throws Exception {
        ExecutorService pool = Executors.newSingleThreadExecutor();
        Thread[] submitters = new Thread[2];
        for (int i = 0; i < 2; i++) {
            submitters[i] = new Thread(() -> {
                try { pool.submit(saving(A, "one")).get(); }
                catch (Exception e) { throw new AssertionError(e); }
            });
        }
        for (Thread t : submitters) t.start();
        for (Thread t : submitters) t.join();
        check(failure != null);
        pool.shutdown();
    }
    // A factory that answers null strands its command, so the executor's order is not proven.
    static ExecutorService replacedWorker() {
        boolean[] refused = new boolean[1];
        return Executors.newSingleThreadExecutor(r -> {
            if (!refused[0]) { refused[0] = true; return null; }
            return new Thread(r);
        });
    }
    static void grandchild() throws Exception {
        Files.createDirectories(Path.of("config"));
        Files.writeString(RACE, "old");
        CountDownLatch go = new CountDownLatch(1);
        Thread t = new Thread(() -> {
            try {
                go.await();
                Thread child = new Thread(() -> {
                    try { result = Files.readString(RACE); } catch (Throwable e) { failure = e; }
                });
                child.start();
                child.join();
            } catch (InterruptedException e) { throw new AssertionError(e); }
        });
        t.start();
        Files.writeString(RACE, "new");
        go.countDown();
        t.join();
        check(failure == null && "new".equals(result));
    }
    interface Write { void run() throws Exception; }
    static void refused(Write write) throws Exception {
        Files.createDirectories(DIR);
        save(A, "old");
        Thread t = new Thread(() -> {
            try { write.run(); } catch (Throwable e) { result = e.toString(); }
        });
        t.start();
        t.join();
        check(failure == null);
        Files.exists(A);
    }
    // Something counted may have changed the folder while a worker's stream was open.
    static void folderLost() throws Exception {
        CountDownLatch opened = new CountDownLatch(1), go = new CountDownLatch(1);
        Files.createDirectories(DIR);
        Thread t = new Thread(() -> {
            try (OutputStream out = Files.newOutputStream(A)) {
                out.write('1');
                opened.countDown();
                go.await();
                out.write('2');
            } catch (Throwable e) { failure = e; }
        });
        t.start();
        opened.await();
        Files.createTempFile(DIR, "x", ".tmp");
        go.countDown();
        t.join();
        Files.exists(A);
    }
    static void text(Path path, String text) {
        try {
            // Night Config's `ConfigWriter`: it flushes, and leaves the writer to be collected.
            var out = Files.newBufferedWriter(path, StandardCharsets.UTF_8, StandardOpenOption.WRITE,
                    StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING);
            out.write(text);
            out.flush();
            out.close();
        } catch (Throwable t) { failure = t; }
    }
    static ScheduledExecutorService saves;
    static Future<?> save;
    // A config plugin saves its file later, on a pool of its own.
    static void plugin(boolean known) throws Exception {
        Files.createDirectories(Path.of("config"));
        // `FileNotFoundAction.CREATE_EMPTY`, then `ConfigParser.parse`.
        if (known) {
            check(Files.notExists(RACE));
            Files.createFile(RACE);
            try (InputStream in = Files.newInputStream(RACE)) {
                var reader = new BufferedReader(new InputStreamReader(in, StandardCharsets.UTF_8.newDecoder()));
                check(reader.read() == -1);
            }
        }
        saves = Executors.newScheduledThreadPool(2);
        save = saves.schedule(() -> {
            try { Thread.sleep(300); } catch (InterruptedException e) { throw new AssertionError(e); }
            text(RACE, "new");
            done = true;
        }, 0, TimeUnit.MILLISECONDS);
    }
    /** The launch after selection. */
    public static void selected(int mode) throws Exception {
        // Selection waited, although nothing here is ordered after the save.
        if (mode != 28) check(done);
        if (mode == 26) Files.exists(RACE);
        if (mode == 27) {
            Throwable caught = null;
            try { Files.readString(RACE); } catch (Throwable e) { caught = e; }
            check(caught != null && caught.getClass().getName().equals("decaf.rt.Refused"));
        }
        save.get();
        if (mode == 25 || mode == 26) check(failure == null && "new".equals(Files.readString(RACE)));
        saves.shutdown();
    }
    static void writers() throws Exception {
        Files.createDirectories(DIR);
        Thread t = new Thread(() -> text(A, "text"));
        t.start();
        t.join();
        check(failure == null && "text".equals(Files.readString(A)));
    }
    static void close() throws Exception {
        ExecutorService pool = Executors.newSingleThreadExecutor();
        pool.execute(() -> { save(A, "one"); done = true; });
        waitUntilDone();
        CountDownLatch opened = new CountDownLatch(1);
        holder = new Thread(() -> {
            try {
                OutputStream out = Files.newOutputStream(B);
                out.write('1');
                opened.countDown();
                late.await();
                out.write('2');
            } catch (Throwable e) { failure = e; }
        });
        // The pool's task is not ordered before this open, so the folder must come from here.
        Files.createDirectories(DIR);
        holder.start();
        opened.await();
        check(failure == null);
    }
    public static void run(int mode) throws Exception {
        if (mode < 12) race(mode / 2, mode % 2 == 0);
        else switch (mode) {
            case 12 -> joined();
            case 13 -> siblings();
            case 14 -> voicechat();
            case 15 -> twice(Executors.newFixedThreadPool(2));
            case 16 -> unorderedSubmitters();
            case 17 -> twice(replacedWorker());
            case 18 -> grandchild();
            case 19 -> refused(() -> Files.newOutputStream(Path.of("elsewhere")).close());
            case 20 -> refused(() -> Files.newOutputStream(B, StandardOpenOption.CREATE_NEW,
                    StandardOpenOption.WRITE).close());
            case 21 -> refused(() -> Files.newOutputStream(A, StandardOpenOption.APPEND).close());
            case 22 -> refused(() -> Files.delete(A));
            case 23 -> folderLost();
            case 25, 26, 27, 28 -> plugin(true);
            case 29 -> plugin(false);
            case 30 -> writers();
            case 31 -> refused(() -> new java.io.FileWriter(A.toFile(), true).close());
            case 32, 33, 34, 35, 36, 37, 38, 39, 40, 41 -> attributes(mode);
            default -> close();
        }
    }
}"#;

const FOLDER: &str = "/horizon/game/saves";
const A: &str = "/horizon/game/saves/a.properties";

#[test]
fn workers_save_known_files_in_order_or_are_counted() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let classes = rt::compile_runtime_with_probe(root, "decaf/rt/sandbox/Saves.java", DRIVER);
    fs::write(root.join("Saver.java"), MOD).unwrap();
    fs::write(root.join("facts"), "").unwrap();
    for (exe, args) in [
        (
            "javac",
            &["--release", "25", "-d", "mod-classes", "Saver.java"][..],
        ),
        ("jar", &["cf", "mod.jar", "-C", "mod-classes", "."][..]),
    ] {
        let status = Command::new(exe).current_dir(root).args(args).status();
        assert!(status.unwrap().success());
    }
    let mut config = VmConfig::from_env(classes.to_str().unwrap()).unwrap();
    config.options.extend([
        "--enable-native-access=ALL-UNNAMED".into(),
        "-Ddecaf.spike.facts=1".into(),
    ]);
    let vm = Vm::create(&config).unwrap();
    {
        let mut thread = vm.attach().unwrap();
        // SAFETY: scoped to this attachment.
        let mut env = unsafe { thread.raw_env() };
        rt::scope(&mut env, |env| {
            rt::register_sandbox(env)?;
            rt::register_mixin(env)?;
            let jar = env
                .new_string(root.join("mod.jar").to_str().unwrap())
                .unwrap();
            let facts = env
                .new_string(root.join("facts").to_str().unwrap())
                .unwrap();
            // 24 is last: it poisons the VM.
            for mode in (0..24).chain(25..=41).chain([24]) {
                let inst = rt::try_install_with_folder("saves")?;
                let sid = rt::active_session_id();
                let class = "decaf/rt/sandbox/Saves";
                env.call_static_method(
                    class,
                    "open",
                    "(Ljava/lang/String;Ljava/lang/String;)V",
                    &[JValue::Object(&jar), JValue::Object(&facts)],
                )
                .map_err(|_| rt::java_error(env))?;
                // The state a real launch saves in. `grandchild` needs `config` itself.
                if !matches!(mode, 18 | 25..=28) {
                    rt::mark_files_unknown()?;
                }
                env.call_static_method(class, "run", "(I)V", &[JValue::Int(mode)])
                    .map_err(|_| {
                        let error = rt::java_error(env);
                        let rows = rt::off_thread_counts_for(sid);
                        let keys = rt::close_empty_session().map(|(.., h)| h.unknown_host_calls());
                        format!("mode {mode}: {error}, {rows:?}, {keys:?}")
                    })?;
                let unordered = rt::unordered_files()?;
                let poison = rt::finish_window(env)?;
                let rows = rt::off_thread_counts_for(sid);
                let (count, _, _, host) = rt::close_empty_session()?;
                let keys = host.unknown_host_calls();
                let shown = format!("mode {mode}: {rows:?}, {keys:?}");
                let row = |key: &str| -> usize {
                    rows.iter()
                        .filter(|(_, k, _)| k.contains(key))
                        .map(|(mods, _, n)| {
                            assert_eq!(mods, &["fixture"], "{shown}");
                            *n
                        })
                        .sum()
                };
                let conflicts = row("concurrent file access");
                let mutations = row("worker file mutation");
                assert_eq!(poison.is_some(), mode == 24, "{poison:?} {shown}");
                match mode {
                    0..=11 => {
                        // `writeString` follows the prefix rule, so it meets the folder first.
                        let path = [A, FOLDER, FOLDER, A, A, FOLDER][mode as usize / 2];
                        let key = format!("concurrent file access ({path})");
                        assert_eq!((conflicts, row(&key)), (1, 1), "{shown}");
                        assert!(host.io_file_unknown(A), "{shown}");
                        if mode % 2 == 0 {
                            // The worker's save was held. The dispatch call was counted.
                            assert_eq!(mutations, 0, "{shown}");
                            if mode == 4 || mode == 6 {
                                let read = if mode == 4 {
                                    "java/io/File#list()"
                                } else {
                                    "java/nio/file/Files#readString("
                                };
                                assert!(
                                    keys.iter().any(|(k, n)| k.contains(read) && *n == 1),
                                    "{shown}"
                                );
                            }
                            assert!(count > 2, "{shown}");
                        } else {
                            // Not delivered, so rule E3's count stays beside the call's own.
                            assert!(mutations > 0, "{shown}");
                            let open = "Files#newOutputStream";
                            assert!(keys.iter().any(|(k, _)| k.contains(open)), "{shown}");
                        }
                    }
                    // The folder declaration's own count, and nothing else.
                    12..=14 | 32 | 36 | 40 => {
                        assert_eq!((count, conflicts, mutations), (1, 0, 0), "{shown}");
                        assert!(unordered.is_empty(), "{unordered:?}");
                        assert!(!host.io_file_unknown(A), "{shown}");
                    }
                    15..=17 => {
                        let key = format!("concurrent file access ({A})");
                        assert_eq!((conflicts, row(&key)), (1, 1), "{shown}");
                        assert!(mutations > 0 && host.io_file_unknown(A), "{shown}");
                    }
                    18 => {
                        let key = "concurrent file access (/horizon/game/config/race)";
                        assert_eq!((count, conflicts, row(key)), (2, 1, 1), "{shown}");
                    }
                    // The save selection waits for. 26 looks for a file which was always there.
                    25 | 26 | 30 => {
                        assert_eq!((count, conflicts, mutations), (1, 0, 0), "{shown}");
                        assert!(unordered.is_empty(), "{unordered:?}");
                        assert!(!host.io_file_unknown("/horizon/game/config/other") || mode == 30);
                    }
                    // Selection's wait orders nothing: a read beside the save is a race.
                    27 => {
                        let key = "concurrent file access (/horizon/game/config/race)";
                        assert_eq!((conflicts, row(key), mutations), (1, 1, 0), "{shown}");
                    }
                    // Outside selection, or once files are unknown, rule E3 stands.
                    28 | 29 | 31 => {
                        assert_eq!(conflicts, 0, "{shown}");
                        assert!(mutations > 0, "{shown}");
                    }
                    33..=35 | 37..=39 | 41 => {
                        let stat = keys
                            .iter()
                            .filter(|(k, _)| k.contains("Files#readAttributes"))
                            .map(|(_, n)| *n)
                            .sum::<usize>();
                        assert_eq!(stat, usize::from(mode != 33), "{shown}");
                        let key = format!("concurrent file access ({A})");
                        let races = usize::from(matches!(mode, 33 | 34));
                        assert_eq!((conflicts, row(&key)), (races, races), "{shown}");
                        if races != 0 {
                            assert!(host.io_file_unknown(A), "{shown}");
                            assert_eq!(mutations > 0, mode == 33, "{shown}");
                        }
                    }
                    19..=22 => {
                        assert_eq!(conflicts, 0, "{shown}");
                        assert!(mutations > 0, "{shown}");
                        // Only the undeclared path leaves the folder known.
                        assert_eq!(host.io_file_unknown(A), mode != 19, "{shown}");
                    }
                    23 => {
                        assert_eq!(conflicts, 0, "{shown}");
                        assert!(mutations > 0 && host.io_file_unknown(A), "{shown}");
                        let write = "OutputStream#write";
                        assert!(keys.iter().any(|(k, _)| k.contains(write)), "{shown}");
                    }
                    _ => {
                        // A finished save is not a joined one: the thread counts stay.
                        assert_eq!((conflicts, mutations), (0, 0), "{shown}");
                        assert_eq!(row("mod thread not joined"), 1, "{shown}");
                        assert_eq!(row("mod thread outlived session"), 2, "{shown}");
                        let b = "/horizon/game/saves/b.properties";
                        assert_eq!(unordered, [A, b]);
                        // The host leaves without the files' order, so it does not vouch for them.
                        assert!(host.io_file_unknown(A) && host.io_file_unknown(b));
                        let before = rt::late_events_for(sid).len();
                        env.call_static_method(class, "late", "()V", &[])
                            .map_err(|_| rt::java_error(env))?;
                        assert!(rt::late_events_for(sid).len() > before, "no late event");
                    }
                }
                rt::teardown_threads(env, sid, true)?;
                drop(inst);
            }
            assert!(rt::try_install_empty().is_err());
            Ok(())
        })
        .unwrap();
    }
    // SAFETY: no attachments remain. Only daemon workers survive.
    unsafe { vm.destroy_bounded(Duration::from_secs(5)) }.unwrap();
}
