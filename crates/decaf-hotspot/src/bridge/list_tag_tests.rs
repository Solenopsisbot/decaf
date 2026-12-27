//! `ListTag` on HotSpot (gamemodels r21). The shim keeps the real `private final List list`
//! field, and the bridge runs each member whose 26.3 body is one call on that list on the
//! shim's own list (`list_tag`). Before, `new ListTag()` handed its `ArrayList` to the host,
//! which cannot read a Java list: the constructor counted, and so did every `size()`,
//! `isEmpty()` and `toString()` after it. 30 mods in the settled set construct one.
//!
//! The test uses a real JVM. A stand-in `ListTag` shim does what the generated boxed stubs
//! do: it has the real field, `ListTag()` is `this(new ArrayList())`, and every member calls
//! `Bridge.call` on its route. A probe then checks each of these:
//!
//! * a new list is empty, prints `[]`, and builds a new `String` each time;
//! * `add` keeps the mod's own `Tag` object, and `get` hands it back;
//! * `AbstractList`'s own iterator runs on `size` and `get`;
//! * `addTag`, `setTag`, `set` and `remove` answer as the real bodies do;
//! * `equals` is `ListTag`'s, not `AbstractList`'s: a plain `ArrayList` with the same
//!   elements is not equal;
//! * `hashCode` is the list's;
//! * an out-of-range `get`, `set` or `remove` throws the list's own
//!   `IndexOutOfBoundsException` (`set` and `remove`: r21 review F4, oracle
//!   `hj-scratch/rv21/OracleListTag.java` on 26.3: `Index 0 out of bounds for length 0`);
//! * an alias route, as `Bridge.alias` links one for another owner, is answered the same.
//!
//! Nothing above reaches the host. Then the `add(int, Object)` stub gets an argument that is
//! not a `Tag`. The real method's cast would throw, so the call goes to its route and
//! counts, and the list does not change.
//!
//! One HotSpot VM per process, so the test runs itself in a child process.

use super::{Facts, State, install, with};
use crate::facts::Shim;
use horizon_native_java::StdHost;
use jni::objects::JString;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) fn java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.ends_with("mixin/impl") || path.ends_with("logging/impl") {
                continue;
            }
            java_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "java") {
            out.push(path);
        }
    }
}

pub(super) fn write_java(base: &Path, rel: &str, content: &str) -> PathBuf {
    let path = base.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, content).unwrap();
    path
}

/// The routes, in the order `facts` pushes them: a route's ID is its index.
const ROUTES: &[(&str, &str)] = &[
    ("<init>", "(Ljava/util/List;)V"),
    ("size", "()I"),
    ("isEmpty", "()Z"),
    ("get", "(I)Lnet/minecraft/nbt/Tag;"),
    ("get", "(I)Ljava/lang/Object;"),
    ("set", "(ILnet/minecraft/nbt/Tag;)Lnet/minecraft/nbt/Tag;"),
    ("set", "(ILjava/lang/Object;)Ljava/lang/Object;"),
    ("add", "(ILnet/minecraft/nbt/Tag;)V"),
    ("add", "(ILjava/lang/Object;)V"),
    ("addTag", "(ILnet/minecraft/nbt/Tag;)Z"),
    ("setTag", "(ILnet/minecraft/nbt/Tag;)Z"),
    ("remove", "(I)Lnet/minecraft/nbt/Tag;"),
    ("remove", "(I)Ljava/lang/Object;"),
    ("clear", "()V"),
    ("hashCode", "()I"),
    ("equals", "(Ljava/lang/Object;)Z"),
    ("toString", "()Ljava/lang/String;"),
];

const TAG: &str = r#"package net.minecraft.nbt;

public interface Tag {
} // Tag
"#;

const STRING_TAG: &str = r#"package net.minecraft.nbt;

public record StringTag(String value) implements Tag {
} // StringTag
"#;

/// The boxed stubs, one route each. javac writes the `Object` bridges (`get`, `set`, `add`,
/// `remove`) as casts to the `Tag` members, so the probe calls routes 4, 6, 8 and 12 itself,
/// as the generated bridges do.
const LIST_TAG: &str = r#"package net.minecraft.nbt;

import decaf.rt.Bridge;
import java.util.AbstractList;
import java.util.ArrayList;
import java.util.List;

public final class ListTag extends AbstractList<Tag> implements Tag {
    // The real field. The shim's constructor never writes it; the bridge does.
    private final List<Tag> list = null;

    public ListTag() {
        this(new ArrayList<>());
    }

    ListTag(List<Tag> list) {
        super();
        Bridge.call(0, this, new Object[] { list });
    }

    public int size() { return Bridge.unI(Bridge.call(1, this, new Object[0])); }
    public boolean isEmpty() { return Bridge.unZ(Bridge.call(2, this, new Object[0])); }
    public Tag get(int i) { return (Tag) Bridge.call(3, this, new Object[] { i }); }
    public Tag set(int i, Tag t) { return (Tag) Bridge.call(5, this, new Object[] { i, t }); }
    public void add(int i, Tag t) { Bridge.call(7, this, new Object[] { i, t }); }
    public boolean addTag(int i, Tag t) { return Bridge.unZ(Bridge.call(9, this, new Object[] { i, t })); }
    public boolean setTag(int i, Tag t) { return Bridge.unZ(Bridge.call(10, this, new Object[] { i, t })); }
    public Tag remove(int i) { return (Tag) Bridge.call(11, this, new Object[] { i }); }
    public void clear() { Bridge.call(13, this, new Object[0]); }
    public int hashCode() { return Bridge.unI(Bridge.call(14, this, new Object[0])); }
    public boolean equals(Object o) { return Bridge.unZ(Bridge.call(15, this, new Object[] { o })); }
    public String toString() { return (String) Bridge.call(16, this, new Object[0]); }
} // ListTag
"#;

/// Each check's outcome, one line each.
const PROBE: &str = r#"package demo;

import decaf.rt.Bridge;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.StringTag;
import net.minecraft.nbt.Tag;

public final class Probe {
    public static String run() {
        StringBuilder out = new StringBuilder();
        ListTag t = new ListTag();
        out.append("empty=").append(t.size()).append('|').append(t.isEmpty()).append('|')
                .append(t).append('|').append(t.toString() != t.toString()).append('\n');
        Tag x = new StringTag("x");
        Tag y = new StringTag("y");
        Tag z = new StringTag("z");
        out.append("add=").append(t.add(x)).append('|').append(t.size()).append('|')
                .append(t.get(0) == x).append('|').append(t.isEmpty()).append('\n');
        List<Tag> seen = new ArrayList<>();
        for (Tag e : t) seen.add(e);
        out.append("iterator=").append(seen).append('\n');
        out.append("tags=").append(t.addTag(1, y)).append('|').append(t.setTag(0, z)).append('|')
                .append(t.set(1, x) == y).append('|').append(t.remove(0) == z).append('|')
                .append(t.size()).append('\n');
        out.append("bridges=").append(Bridge.call(4, t, new Object[] { 0 }) == x).append('|')
                .append(Bridge.call(6, t, new Object[] { 0, y }) == x).append('|');
        Bridge.call(8, t, new Object[] { 1, z });
        out.append(Bridge.call(12, t, new Object[] { 1 }) == z).append('|').append(t.size()).append('\n');
        ListTag u = new ListTag();
        u.add(y);
        out.append("equals=").append(t.equals(u)).append('|')
                .append(t.hashCode() == List.of(y).hashCode()).append('|')
                .append(t.equals(new ArrayList<>(List.of(y)))).append('|')
                .append(t.equals(t)).append('|').append(t.equals(null)).append('|')
                .append(t.equals(new ListTag())).append('\n');
        try {
            t.get(5);
            out.append("oob=none\n");
        } catch (IndexOutOfBoundsException e) {
            out.append("oob=").append(e.getMessage()).append('\n');
        }
        // r21 review F4: `set` and `remove` past the end throw the list's own exception too.
        out.append("oob_change=");
        for (int i : new int[] { 5, -1 }) {
            try {
                t.set(i, z);
                out.append("none");
            } catch (IndexOutOfBoundsException e) {
                out.append(e.getMessage());
            }
            out.append('|');
            try {
                t.remove(i);
                out.append("none");
            } catch (IndexOutOfBoundsException e) {
                out.append(e.getMessage());
            }
            out.append('|');
        }
        out.append(t.size()).append('|').append(t.get(0) == y).append('\n');
        int alias = Bridge.alias(1, "net/minecraft/nbt/CollectionTag");
        out.append("alias=").append(alias != 1).append('|')
                .append(Bridge.call(alias, u, new Object[0])).append('\n');
        t.clear();
        out.append("clear=").append(t.size()).append('|').append(t).append('\n');
        return out.toString();
    }

    /**
     * A list whose `get` refuses every index while `set` and `remove` change it and hand back a
     * non-`Tag` (r21 re-review FU4): the real body's `checkcast` would throw a
     * `ClassCastException` the bridge cannot spell, so each is refused, and counted.
     */
    public static String pathological() throws ReflectiveOperationException {
        // Raw, so no checkcast of its own stops "not a tag" before the bridge sees it (a typed
        // `(Tag) (Object)` cast throws ClassCastException inside the list).
        @SuppressWarnings({"rawtypes", "unchecked"})
        List<Tag> odd = new java.util.AbstractList() {
            public Object get(int i) { throw new IndexOutOfBoundsException("odd"); }
            public int size() { return 1; }
            public Object set(int i, Object e) { return "not a tag"; }
            public Object remove(int i) { return "not a tag"; }
        };
        java.lang.reflect.Constructor<ListTag> make = ListTag.class.getDeclaredConstructor(List.class);
        make.setAccessible(true);
        ListTag t = make.newInstance(odd);
        StringBuilder out = new StringBuilder();
        try {
            t.set(0, new StringTag("x"));
            out.append("none");
        } catch (Throwable e) {
            out.append(e.getClass().getName());
        }
        out.append('|');
        try {
            t.remove(0);
            out.append("none");
        } catch (Throwable e) {
            out.append(e.getClass().getName());
        }
        return out.toString();
    }

    /** The `add(int, Object)` stub with an argument that is not a `Tag`. */
    public static String foreign() {
        ListTag t = new ListTag();
        try {
            Bridge.call(8, t, new Object[] { 0, "not a tag" });
        } catch (Throwable e) {
            // Whatever the route answers, the list must not change.
        }
        return "size=" + t.size();
    }
} // Probe
"#;

#[test]
fn list_tag_runs_on_the_shims_own_list() {
    if std::env::var_os("DECAF_LIST_TAG_CHILD").is_none() {
        let name = "bridge::list_tag_tests::list_tag_runs_on_the_shims_own_list";
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("DECAF_LIST_TAG_CHILD", "1")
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
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = crate_dir.join(format!("../../scratch/list-tag-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let src = out.join("src");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let mut sources = Vec::new();
    java_sources(&crate_dir.join("java/decaf/rt"), &mut sources);
    sources.push(write_java(&src, "net/minecraft/nbt/Tag.java", TAG));
    sources.push(write_java(
        &src,
        "net/minecraft/nbt/StringTag.java",
        STRING_TAG,
    ));
    sources.push(write_java(&src, "net/minecraft/nbt/ListTag.java", LIST_TAG));
    sources.push(write_java(&src, "demo/Probe.java", PROBE));
    let javac = Command::new("javac")
        .args(["--release", "25", "-d"])
        .arg(&classes)
        .args(&sources)
        .output()
        .unwrap();
    assert!(
        javac.status.success(),
        "javac failed:\n{}",
        String::from_utf8_lossy(&javac.stderr)
    );

    use decaf_hotspot::vm::{Vm, VmConfig};
    let mut config = VmConfig::from_env(&classes.to_string_lossy()).unwrap();
    config
        .options
        .push("--enable-native-access=ALL-UNNAMED".into());
    let vm = Vm::create(&config).unwrap();
    let mut attachment = vm.attach().unwrap();
    // SAFETY: every JNI reference the test makes is released before detaching.
    let mut env = unsafe { attachment.raw_env() };
    let result = super::scope(&mut env, |env| -> Result<(), String> {
        crate::sandbox::register(env)?;
        let mut facts = Facts::default();
        facts.insert_class(super::LIST_TAG, Shim::default());
        for (name, descriptor) in ROUTES {
            facts.push_member(false, false, super::LIST_TAG, name, descriptor);
        }
        let state = State::try_new(StdHost::with_counted_history(), facts)?;
        let session = install(state);

        let mut probe = |method: &str| -> String {
            let ran = env
                .call_static_method("demo/Probe", method, "()Ljava/lang/String;", &[])
                .and_then(|v| v.l());
            assert!(
                ran.is_ok(),
                "Probe.{method} threw: {}",
                crate::java_error(env)
            );
            env.get_string(&JString::from(ran.unwrap())).unwrap().into()
        };
        assert_eq!(
            probe("run"),
            "empty=0|true|[]|true\n\
             add=true|1|true|false\n\
             iterator=[StringTag[value=x]]\n\
             tags=true|true|true|true|1\n\
             bridges=true|true|true|1\n\
             equals=true|true|false|true|false|false\n\
             oob=Index 5 out of bounds for length 1\n\
             oob_change=Index 5 out of bounds for length 1|Index 5 out of bounds for length 1|\
             Index -1 out of bounds for length 1|Index -1 out of bounds for length 1|1|true\n\
             alias=true|1\n\
             clear=0|[]\n",
        );
        // Nothing reached the host: no call counted, no refusal raised.
        assert_eq!(
            with(|s| s.backend.host().unknown_host_call_count()),
            0,
            "the host counted a call"
        );
        assert!(
            with(|s| s.raised.is_empty()),
            "refusals raised: {:?}",
            with(|s| s.raised.clone())
        );
        // A list that changed at an index its `get` refused, handing back a non-`Tag`: refused,
        // and each refusal counted (`decaf.rt.Refused` logs itself into the session's
        // refusals when it is made), not only raised (r21 re-review FU4).
        let refusals = with(|s| s.refusals.len());
        assert_eq!(probe("pathological"), "decaf.rt.Refused|decaf.rt.Refused");
        assert_eq!(
            with(|s| s.refusals.len()) - refusals,
            2,
            "a cast_after refusal was not counted: {:?}",
            with(|s| s.refusals.clone())
        );
        // A cast the real method fails on is the route's: counted, and the list unchanged.
        assert_eq!(probe("foreign"), "size=0");
        assert_eq!(
            with(|s| s.backend.host().unknown_host_call_count()),
            1,
            "the unchecked add did not go to its route"
        );
        drop(session);
        Ok(())
    });
    attachment.detach().unwrap();
    // SAFETY: the test's only attachment is detached.
    unsafe { vm.destroy() }.unwrap();
    let _ = std::fs::remove_dir_all(&out);
    result.unwrap();
}
