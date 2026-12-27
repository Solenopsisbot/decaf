"""H7 scale probe (docs/hotspot/mixin.md, "Memory and startup at 200 mods").

Generates N synthetic Fabric mods and launches them all at once, twice per round:

* ``plain``: each mod is a Target class, ten filler classes and an entrypoint that calls
  them all. No mixin configs, so the real Mixin never boots.
* ``woven``: the same mods, each with a config of three mixins on its own Target
  (cancellable ``@Inject`` HEAD, ``@ModifyArg``, ``@Redirect``) and an ``@Accessor``
  interface; every fourth mod also injects into the previous mod's Target (cross-mod).

The difference is what weaving costs on HotSpot: booting Mixin, selecting and preparing
every config, and transforming each target before H6's rewrite. The rewrite cache is off,
so every run pays the full rewrite in both variants. Run inside agentbox after
``scripts/build.sh`` (it sets ``BIN``, ``CP_FABRIC`` and ``SPIKE``):

    python3 crates/decaf-hotspot/scripts/mixin_scale.py "$BIN" "$CP_FABRIC" \\
        "$SPIKE/facts/fabric.txt" scratch/mixin-scale --mods 200 --runs 3

Prints one JSON object: the median of each measurement per variant, and every run.
"""
import argparse
import json
import os
import statistics
import subprocess
import sys
import zipfile
from pathlib import Path

FILLERS = 10


def sources(i: int, woven: bool) -> dict[str, str]:
    p = f"m{i}"
    out = {
        f"{p}/Target.java": f"""package {p};
public class Target {{
    private int secret = {i};
    public static int count() {{ return 5; }}
    public int value(int x) {{ return helper(x); }}
    static int helper(int x) {{ return x; }}
    public String greet() {{ return name(); }}
    String name() {{ return "plain"; }}
    public void work() {{ secret++; }}
}}""",
        f"{p}/Init.java": f"""package {p};
public class Init {{
    public static int sink;
    public static void run() {{
        Target t = new Target();
        t.work();
        sink += Target.count() + t.value(1) + t.greet().length();
        {" ".join(f"sink += F{k}.f(sink);" for k in range(FILLERS))}
    }}
}}""",
    }
    for k in range(FILLERS):
        out[f"{p}/F{k}.java"] = (f"package {p}; public class F{k} {{ "
                                 f"public static int f(int x) {{ return x * {k + 3} + {i}; }} }}")
    if woven:
        out[f"{p}/mixin/TargetMixin.java"] = f"""package {p}.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
@Mixin({p}.Target.class)
public class TargetMixin {{
    @Inject(method = "count()I", at = @At("HEAD"), cancellable = true)
    private static void count(CallbackInfoReturnable<Integer> cir) {{ cir.setReturnValue(42); }}
    @ModifyArg(method = "value", at = @At(value = "INVOKE", target = "L{p}/Target;helper(I)I"), index = 0)
    private int add(int x) {{ return x + 100; }}
    @Redirect(method = "greet", at = @At(value = "INVOKE", target = "L{p}/Target;name()Ljava/lang/String;"))
    private String name({p}.Target self) {{ return "redirected"; }}
}}"""
        out[f"{p}/mixin/TargetAccess.java"] = f"""package {p}.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
@Mixin({p}.Target.class)
public interface TargetAccess {{ @Accessor("secret") int getSecret(); }}"""
        if i > 0 and i % 4 == 0:
            q = f"m{i - 1}"
            out[f"{p}/mixin/NeighbourMixin.java"] = f"""package {p}.mixin;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.*;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
@Mixin({q}.Target.class)
public class NeighbourMixin {{
    @Inject(method = "work", at = @At("RETURN"))
    private void after(CallbackInfo ci) {{ }}
}}"""
    return out


def build(root: Path, mods: int, woven: bool, cp: str) -> list[Path]:
    src, classes, jars = root / "src", root / "classes", root / "jars"
    for d in (src, classes, jars):
        d.mkdir(parents=True, exist_ok=True)
    files = []
    for i in range(mods):
        for name, text in sources(i, woven).items():
            path = src / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
            files.append(str(path))
    argfile = root / "sources.txt"
    argfile.write_text("\n".join(files))
    subprocess.run(["javac", "--release", "25", "-nowarn", "-cp", cp, "-d", str(classes), f"@{argfile}"],
                   check=True)
    out = []
    for i in range(mods):
        p = f"m{i}"
        meta = {"schemaVersion": 1, "id": f"m{i}", "version": "1.0.0", "entrypoints": {"main": [f"{p}.Init::run"]}}
        mixins = []
        if woven:
            meta["mixins"] = [f"{p}.mixins.json"]
            mixins = ["TargetMixin", "TargetAccess"] + (["NeighbourMixin"] if i > 0 and i % 4 == 0 else [])
            if i > 0 and i % 4 == 0:
                meta["depends"] = {f"m{i - 1}": "*"}
        jar = jars / f"{p}.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", json.dumps(meta))
            if woven:
                z.writestr(f"{p}.mixins.json", json.dumps(
                    {"required": True, "package": f"{p}.mixin", "mixins": mixins,
                     "injectors": {"defaultRequire": 1}}))
            for cls in sorted((classes / p).rglob("*.class")):
                z.write(cls, str(cls.relative_to(classes)))
        out.append(jar)
    return out


def launch(binary: str, cp: str, facts: str, jars: list[Path]) -> dict:
    env = dict(os.environ)
    # The spike's facts/fabric.txt has no shim-release header: opt in to spike mode (realpack-r13).
    env.setdefault("DECAF_SPIKE_FACTS", "1")
    env["DECAF_JVM_OPTS"] = ("-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xmx640m "
                             "-Ddecaf.rewrite.cache=off")
    done = subprocess.run([binary, "run", "--kind", "main", "--cp", cp, "--facts", facts,
                           *map(str, jars)], env=env, capture_output=True, text=True, check=True)
    report = json.loads(done.stdout)
    return {
        "verdict": report["verdict"],
        "failed": len(report.get("failed", [])),
        "counted": report.get("unknown_host_call_count"),
        "seed_ms": report["timing"]["seed_ms"],
        "load_and_entry_ms": report["timing"]["load_and_entry_ms"],
        "total_ms": report["timing"]["total_ms"],
        "classes_transformed": report["timing"]["classes_transformed"],
        "rss_after_entry_kib": report["rss_kib"]["after_entry"],
        "rss_hwm_kib": report["rss_kib"]["hwm_end"],
        "mixin": report.get("mixin"),
    }


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("cp")
    ap.add_argument("facts")
    ap.add_argument("out", type=Path)
    ap.add_argument("--mods", type=int, default=200)
    ap.add_argument("--runs", type=int, default=3)
    args = ap.parse_args()
    variants = {name: build(args.out / name, args.mods, name == "woven", args.cp)
                for name in ("plain", "woven")}
    runs = {name: [] for name in variants}
    # Alternate the variants so drift on the machine lands on both.
    for _ in range(args.runs):
        for name, jars in variants.items():
            runs[name].append(launch(args.binary, args.cp, args.facts, jars))
            print(name, json.dumps({k: v for k, v in runs[name][-1].items() if k != "mixin"}),
                  file=sys.stderr)
    keys = ("seed_ms", "load_and_entry_ms", "total_ms", "rss_after_entry_kib", "rss_hwm_kib",
            "classes_transformed")
    medians = {name: {k: statistics.median(r[k] for r in rs) for k in keys} for name, rs in runs.items()}
    print(json.dumps({"mods": args.mods, "runs": args.runs, "median": medians, "all": runs}, indent=1))


if __name__ == "__main__":
    main()
