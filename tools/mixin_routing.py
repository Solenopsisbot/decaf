#!/usr/bin/env python3
# Adapted from sunrise-org/sunrise branch java-mods (commit c2a2acb5e1), MIT, by UMCEKO; used with permission.

"""Classify skipped Minecraft mixin plans against Sunrise's port ledger.

The routing rule is adapted from sunrise-org/sunrise ``java-mods`` at commit
``c2a2acb5e1``.  Inputs can be probe JSON files or jars.  A jar is probed with
``horizon-native-java --mixin-plans`` when ``--probe`` is supplied.
"""

from __future__ import annotations

import argparse
import collections
import json
import re
import subprocess
from pathlib import Path
from typing import Any, Iterable

GAME_PREFIXES = ("net/minecraft/", "com/mojang/")
OWNED = ("ported", "mapped", "named", "structural", "linked")
WEAK = ("mentioned", "inferred", "absent", "none", "unknown")
STATUSES = ("ported", "mapped", "named", "structural", "linked", "inferred", "mentioned", "skipped", "absent")
PLAN_GROUPS = (
    ("plans", "inject"),
    ("unresolved", "inject"),
    ("anchor_plans", "anchor"),
    ("unresolved_anchor_plans", "anchor"),
    ("modify_arg_plans", "modify-arg"),
    ("unresolved_modify_arg_plans", "modify-arg"),
    ("modify_variable_plans", "modify-variable"),
    ("unresolved_modify_variable_plans", "modify-variable"),
)
# Audited departures in mod/src/game_hooks.rs: these bindings cannot promise
# the vanilla point/population for the report's server-wide view. Keep the
# mapping visible as a candidate, but do not count it as recovered behaviour.
HOOK_DEPARTURES = {
    "java_base_player_tick_tail": "Player.tick TAIL fires late; the host counts each departure",
    "java_server_tick_head": "binding promises the tickServer moment for single player only",
    "java_server_tick_tail": "binding promises the tickServer moment for single player only",
}


def read_verdicts(directory: Path) -> dict[str, str]:
    """Read the second column of Sunrise's tab-separated verdict maps."""
    result: dict[str, str] = {}
    for path in sorted(directory.glob("*.tsv")):
        for line in path.read_text(encoding="utf-8").splitlines():
            fields = [part.strip() for part in line.split("\t")]
            if len(fields) >= 2 and fields[0] and fields[1] and not fields[0].startswith("#"):
                result[fields[0]] = fields[1]
    return result


def _entry(ledger: dict[str, Any], key: str) -> dict[str, Any]:
    for status in STATUSES:
        if ledger.get(status, {}).get(key) is not None:
            value = ledger[status][key]
            # Sunrise's Native.info requires a function id for an owned row.
            entries = value if isinstance(value, list) else [value]
            function_ids = []
            for item in entries:
                if isinstance(item, int):
                    function_ids.append(item)
                elif isinstance(item, dict) and isinstance(item.get("fn"), int):
                    function_ids.append(item["fn"])
            function_ids = [i for i in function_ids if 0 <= i < len(ledger.get("fns", []))]
            owned = status in OWNED and bool(function_ids)
            locations = [f'{ledger["fns"][i]["file"]}:{ledger["fns"][i]["line"]}' for i in function_ids[:3]]
            return {"status": status, "owned": owned, "entry": value, "locations": locations}
    return {"status": "none" if key in ledger.get("methods", {}) else "unknown", "owned": False, "entry": {}}


def verdict_of(verdicts: dict[str, str] | None, key: str) -> str | None:
    """Return Sunrise's verdict for ``Class.method`` using its nested-class fallback."""
    if not verdicts:
        return None
    owner, _, rest = key.partition("#")
    method = rest.partition("(")[0]
    simple = owner.rsplit("/", 1)[-1]
    for candidate in (simple, simple.rsplit("$", 1)[-1]):
        value = verdicts.get(f"{candidate}.{method}")
        if value is not None:
            return value
    return None


def route(mechanism: str, native: dict[str, Any], key: str = "", verdicts: dict[str, str] | None = None) -> str:
    """The adapted Sunrise ``mod_replaces.route`` decision rule."""
    if mechanism == "access":
        return "inert"
    if mechanism == "listener":
        return "native-hook"
    status = native.get("status", "unknown")
    if mechanism == "mixin" and status in WEAK:
        verdict = verdict_of(verdicts, key) or ""
        if verdict in ("port", "inline"):
            return "java"
        if verdict == "missing" or verdict.startswith("skip:"):
            return "java-already"
        return "undecided"
    if mechanism == "implement" or not native.get("owned", False):
        return "java-already"
    if mechanism == "mixin":
        return "java"
    return "java-already" if key.startswith("net/minecraft/client/gui/") else "java-own-type"


def _target(row: dict[str, Any]) -> tuple[str, str, str]:
    owner = str(row.get("target_owner") or row.get("target") or "")
    name = str(row.get("method") or row.get("target_method") or "")
    descriptor = str(row.get("descriptor") or row.get("method_descriptor") or "")
    if "#" in owner:
        owner, rest = owner.split("#", 1)
        if not name:
            match = re.match(r"([^()]+)(\(.*)$", rest)
            name, descriptor = (match.group(1), match.group(2)) if match else (rest, descriptor)
    if not descriptor and "(" in name:
        name, descriptor = name.split("(", 1)
        descriptor = "(" + descriptor
    return owner.replace(".", "/"), name, descriptor


def _anchor(row: dict[str, Any]) -> str:
    value = row.get("at", row.get("anchor", ""))
    if isinstance(value, list):
        value = value[0] if value else ""
    return str(value).split("(", 1)[0].split(":", 1)[0].upper()


def _site_blocks(text: str) -> list[dict[str, Any]]:
    rows = []
    for block in re.findall(r"GameHookSite\s*\{(.*?)(?=\n\s*\},)", text, re.S):
        def find(pattern: str, default: str = "") -> str:
            match = re.search(pattern, block)
            return match.group(1) if match else default
        anchors = re.search(r"anchors:\s*&\[([^]]*)\]", block)
        rows.append({
            "hook": find(r'hook:\s*"([^"]+)"'),
            "owner": find(r'target_owner:\s*"([^"]+)"'),
            "name": find(r'target_name:\s*"([^"]+)"'),
            "descriptor": find(r'target_descriptor:\s*"([^"]+)"'),
            "anchors": re.findall(r'"([A-Z]+)"', anchors.group(1)) if anchors else [],
            "contract": "cancel" if "GameHookContract::Cancel" in block else "listen",
            "version": int(find(r"version:\s*(\d+)", "0")),
            "side": find(r"side:\s*Some\(MixinSide::(\w+)\)").lower(),
            "note": find(r'note:\s*"([^"]+)"'),
        })
    return rows


def load_hook_sites(root: Path, native_hooks: Path | None = None) -> list[dict[str, Any]]:
    """Read exact site mappings and their current host bindings, never fuzzy hook names."""
    files = [(root / "crates/horizon-native-java/src/lib.rs", "mod-api"),
             (root / "crates/horizon-native-java/src/hook_shapes.rs", "java-tier")]
    api = {}
    if native_hooks and native_hooks.is_file():
        payload = json.loads(native_hooks.read_text(encoding="utf-8"))
        api = {str(row["name"]): row for row in payload.get("hooks", []) if isinstance(row, dict)}
    host = root / "mod/src/game_hooks.rs"
    host_text = host.read_text(encoding="utf-8") if host.is_file() else ""
    bound_match = re.search(r"const BOUND:.*?=\s*&\[(.*?)\n\];", host_text, re.S)
    bound = set(re.findall(r'\(\s*"([^"]+)"', bound_match.group(1))) if bound_match else set()
    cancel_match = re.search(r"const CANCELS:.*?=\s*&\[(.*?)\];", host_text, re.S)
    cancels = set(re.findall(r'"([^"]+)"', cancel_match.group(1))) if cancel_match else set()
    unbound_match = re.search(r"const UNBOUND:.*?=\s*&\[(.*?)\n\];", host_text, re.S)
    unbound = dict(re.findall(r'\(\s*"([^"]+)"\s*,\s*"([^"]+)"', unbound_match.group(1))) if unbound_match else {}
    sites = []
    for path, source in files:
        if not path.is_file():
            continue
        for site in _site_blocks(path.read_text(encoding="utf-8")):
            site["source"] = source
            public = api.get(site["hook"], {})
            site["mod_api"] = source == "mod-api" and public.get("version") == site["version"] and public.get("mod_api", {}).get("contract") == site["contract"]
            site["bound"] = site["hook"] in bound and (source == "java-tier" or site["mod_api"])
            site["can_cancel"] = site["hook"] in cancels
            site["binding_note"] = unbound.get(site["hook"], site["note"])
            site["departure"] = HOOK_DEPARTURES.get(site["hook"])
            sites.append(site)
    return sites


def descriptor_parts(descriptor: str) -> tuple[list[str], str] | None:
    """Read a JVM method descriptor without inferring missing arguments or locals."""
    token = r"(?:\[*(?:[BCDFIJSZ]|L[^;()]+;))"
    match = re.fullmatch(rf"\(((?:{token})*)\)({token}|V)", descriptor)
    if not match:
        return None
    return re.findall(token, match[1]), match[2]


def callback_fits(plan: dict[str, Any], site: dict[str, Any]) -> bool:
    target = descriptor_parts(site["descriptor"])
    callback = descriptor_parts(str(plan.get("callback_descriptor", "")))
    if not target or not callback or callback[1] != "V":
        return False
    info = "Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo" + ("Returnable" if target[1] != "V" else "") + ";"
    return callback[0] in (target[0], target[0] + [info], [info])


def hook_for(plan: dict[str, Any], sites: Iterable[dict[str, Any]]) -> dict[str, Any] | None:
    owner, name, descriptor = _target(plan)
    anchor = _anchor(plan)
    injector = plan.get("injector", plan.get("kind", "inject"))
    if injector not in ("inject", "@Inject", "callback") or plan.get("unresolved"):
        return None
    if any(plan.get(field) is not None for field in ("ordinal", "shift", "slice")):
        return None
    for site in sites:
        if not site.get("bound", False) or site.get("departure"):
            continue
        if site["owner"] != owner or site["name"] != name:
            continue
        if descriptor and site["descriptor"] != descriptor:
            continue
        if (anchor or "HEAD") not in site["anchors"]:
            continue
        if plan.get("side") == "client" and site.get("side") == "server":
            continue
        if bool(plan.get("cancellable")) and not site.get("can_cancel", False):
            continue
        if not callback_fits(plan, site):
            continue
        return site
    return None


def plans_from_payload(payload: dict[str, Any], source: str = "", corpus: str = "", mod: str = "") -> list[dict[str, Any]]:
    result = []
    if payload.get("status", "ok") != "ok":
        raise ValueError(f"{source}: unsuccessful probe capture")
    if not any(group in payload for group, _ in PLAN_GROUPS):
        raise ValueError(f"{source}: not a mixin-plans probe capture")
    default_mod = str(mod or payload.get("mod") or payload.get("id") or source or "unknown")
    sides: dict[str, set[str]] = {}
    for config in payload.get("configs", []):
        for label in ("mixins", "client", "server"):
            for name in config.get(label, []):
                sides.setdefault(name.replace(".", "/"), set()).add("common" if label == "mixins" else label)
    for group, injector in PLAN_GROUPS:
        for row in payload.get(group, []) or []:
            if not isinstance(row, dict):
                continue
            item = dict(row)
            item["injector"] = item.get("injector", "redirect" if item.get("redirect") else "inject" if injector == "anchor" else injector)
            item["unresolved"] = group.startswith("unresolved")
            item["mod"] = str(item.get("mod") or default_mod)
            item["source"] = source
            item["corpus"] = corpus
            callback_owner = str(item.get("callback", "")).partition("#")[0].replace(".", "/")
            side = sides.get(callback_owner, set())
            item["side"] = item.get("side") or (next(iter(side)) if len(side) == 1 else "common" if side else "unknown")
            owner, name, descriptor = _target(item)
            if owner.startswith(GAME_PREFIXES) and name:
                item.update({"target_owner": owner, "method": name, "descriptor": descriptor})
                result.append(item)
    return result


def classify(plan: dict[str, Any], ledger: dict[str, Any], sites: list[dict[str, Any]], verdicts: dict[str, str]) -> dict[str, Any]:
    owner, name, descriptor = _target(plan)
    key = f"{owner}#{name}"
    native = _entry(ledger, key)
    entry = native.get("entry") or {}
    # The ledger's ``client`` flag means the method *calls a client effect*;
    # even LivingEntity.die has it. It is not a physical-side classification.
    client = (plan.get("side") == "client"
              or owner.startswith(("net/minecraft/client/", "com/mojang/blaze3d/", "com/mojang/renderpearl/", "com/mojang/realmsclient/")))
    routing = route("mixin", native, key, verdicts)
    site = hook_for(plan, sites) if routing == "java" else None
    candidates = [{"hook": item["hook"], "bound": item.get("bound", False), "note": item.get("binding_note", ""), "departure": item.get("departure")}
                  for item in sites if item["owner"] == owner and item["name"] == name
                  and (not descriptor or item["descriptor"] == descriptor)]
    if client:
        verdict = "client-gui"
    elif routing == "java":
        verdict = "hooked" if site else "lost"
    elif routing == "java-already":
        verdict = "not-ported"
    else:
        verdict = "undecided"
    return {**plan, "mod": str(plan.get("mod", "unknown")), "corpus": str(plan.get("corpus", "")),
            "target_owner": owner, "method": name, "descriptor": descriptor,
            "key": key, "native_status": native["status"], "native_owned": native["owned"],
            "native_entry": entry, "native_locations": native.get("locations", []),
            "port_verdict": verdict_of(verdicts, key), "routing": routing, "verdict": verdict,
            "hook": site["hook"] if site else None, "hook_note": site.get("note") if site else None,
            "hook_candidates": candidates}


def analyze(plans: Iterable[dict[str, Any]], ledger: dict[str, Any], sites: list[dict[str, Any]], verdicts: dict[str, str] | None = None) -> dict[str, Any]:
    verdicts = verdicts or {}
    rows = [classify(plan, ledger, sites, verdicts) for plan in plans]
    unique = {}
    for row in rows:
        # Corpus membership and all selectors matter: two ordinals or two
        # platform variants are separate plans, even for the same handler.
        identity = json.dumps(row, sort_keys=True)
        unique.setdefault(identity, row)
    rows = sorted(unique.values(), key=lambda row: (row["corpus"], row["mod"], row["key"], row.get("injector", ""), _anchor(row)))
    counts = collections.Counter(row["verdict"] for row in rows)
    by_corpus: dict[str, collections.Counter[str]] = {}
    for row in rows:
        by_corpus.setdefault(row["corpus"] or "unspecified", collections.Counter())[row["verdict"]] += 1
    groups: dict[tuple[str, str], list[dict[str, Any]]] = {}
    for row in rows:
        if row["verdict"] == "lost":
            groups.setdefault((row["key"], row["descriptor"]), []).append(row)
    backlog = []
    for group in groups.values():
        first = group[0]
        backlog.append({"target": first["key"], "descriptor": first["descriptor"],
                        "injectors": sorted({str(r.get("injector", "")) for r in group}),
                        "anchors": sorted({_anchor(r) for r in group}),
                        "mods": len({r["mod"] for r in group}), "plans": len(group),
                        "mod_names": sorted({r["mod"] for r in group}),
                        "known_sites": sorted({site["hook"] for r in group for site in r["hook_candidates"]})})
    backlog.sort(key=lambda row: (-row["mods"], -row["plans"], row["target"], row["descriptor"]))
    return {"rows": rows, "counts": dict(sorted(counts.items())),
            "corpora": {key: dict(sorted(value.items())) for key, value in sorted(by_corpus.items())},
            "backlog": backlog}


def render_markdown(result: dict[str, Any], sample_note: str = "") -> str:
    lines = ["# Mixin routing against Sunrise", "",
             "This report joins Decaf game-class mixin plans to Sunrise's port ledger.",
             "A `lost` row targets a method Sunrise owns and has no fitting bound hook site.",
             "A `hooked` row fits a currently bound mod API/Java-tier site (static coverage only).",
             "`not-ported` means an explicit ledger/verdict decision says native does not own it. `client-gui` marks client surfaces.",
             "`undecided` preserves weak ledger evidence or an unresolved verdict map row.", ""]
    if sample_note:
        lines += [sample_note, ""]
    lines += ["## Method", "", "The native status follows Sunrise's ledger precedence. The adapted `route` rule requires a real Rust function for `ported`, `mapped`, `named`, `structural`, and `linked` ownership. Weak statuses use `tools/port_map/*.tsv` (`Class.method`, then nested-class fallback): `port`/`inline` route to Java, `missing`/`skip:*` mean not-ported, and no decision stays undecided. The ledger groups overloads by class and method; the report preserves the probe descriptor, with `(unspecified)` for a name-only selector.", "",
              "Hook coverage reads the explicit `GAME_HOOK_SITES`/`JAVA_TIER_SITES` mappings, checks the public contract against `native-hooks.json`, and requires a host `BOUND` entry in `mod/src/game_hooks.rs`. It checks injector family, anchor, side, cancellation, selector modifiers and callback arguments/return type. Name-only selectors may resolve to the hook's descriptor only when the callback fits, as the runtime does. A runtime-known but unbound site stays lost. Event listeners in `docs/mod-hooks.md` do not by themselves implement mixin callbacks at the same-named point.", ""]
    lines += ["## Counts", "", "| corpus | plans | lost | hooked | not-ported | client-gui | undecided |", "|---|---:|---:|---:|---:|---:|---:|"]
    for corpus, counts in result["corpora"].items():
        lines.append("| %s | %d | %d | %d | %d | %d | %d |" % (corpus, sum(counts.values()), counts.get("lost", 0), counts.get("hooked", 0), counts.get("not-ported", 0), counts.get("client-gui", 0), counts.get("undecided", 0)))
    lines += ["", "## Top 50 hook backlog", "", "Lost targets ranked by distinct mods, then plans. A known site names a mapping to repair or extend; it does not promise coverage of these plans.", "", "| rank | target | descriptor | injectors | anchors | mods | plans | known sites |", "|---:|---|---|---|---|---:|---:|---|"]
    for rank, row in enumerate(result["backlog"][:50], 1):
        lines.append("| %d | `%s` | `%s` | %s | %s | %d | %d | %s |" % (rank, row["target"], row["descriptor"] or "(unspecified)", ", ".join(row["injectors"]), ", ".join(row["anchors"]), row["mods"], row["plans"], ", ".join(row["known_sites"]) or "—"))
    if not result["backlog"]:
        lines.append("| | none in the supplied sample | | | | 0 | 0 | |")
    lines += ["", "These are static candidate plans, including unresolved discovery rows. Counts preserve each corpus, source jar, callback and selector; only exact duplicate rows collapse. They do not prove activation, successful callback execution, behaviour parity, or a whole mod working. A missing capture fails the run rather than counting as zero. Unknown ledger methods remain undecided. Client surfaces are separated before ranking the server hook backlog.", ""]
    return "\n".join(lines)


def _payload_paths(paths: list[Path], probe: Path | None, corpus: str, mods: dict[str, str] | None = None) -> list[dict[str, Any]]:
    payloads = []
    plans = []
    for path in paths:
        if path.is_dir():
            suffix = "*.jar" if probe is not None else "*.json"
            children = sorted(path.glob(suffix))
            if not children:
                raise ValueError(f"{path}: no {suffix} inputs")
            plans.extend(_payload_paths(children, probe, corpus or path.name, mods))
        elif path.suffix == ".jar":
            if probe is None:
                raise SystemExit("--probe is required for jar inputs")
            proc = subprocess.run([str(probe), "--json", "--mixin-plans", str(path)], capture_output=True, text=True, check=True)
            payloads.append((json.loads(proc.stdout), path.stem, corpus))
        else:
            payloads.append((json.loads(path.read_text(encoding="utf-8")), path.stem, corpus))
    for payload, source, label in payloads:
        if mods and source not in mods:
            raise ValueError(f"{source}: input has no mod identity in the supplied manifest")
        plans.extend(plans_from_payload(payload, source, label, (mods or {}).get(source, "")))
    return plans


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--plans", action="append", type=Path, default=[])
    parser.add_argument("--corpus", action="append", type=Path, default=[])
    parser.add_argument("--probe", type=Path)
    parser.add_argument("--manifest", type=Path, help="corpus manifest: lists of {slug, filename/file} rows, to join platform variants")
    parser.add_argument("--ledger", type=Path, required=True)
    parser.add_argument("--port-map", type=Path)
    parser.add_argument("--hooks", type=Path)
    parser.add_argument("--root", type=Path, default=Path("."))
    parser.add_argument("--output", type=Path)
    parser.add_argument("--json-output", type=Path)
    args = parser.parse_args()
    if not args.plans and not args.corpus:
        parser.error("at least one --plans or --corpus input is required")
    mods = {}
    if args.manifest:
        manifest = json.loads(args.manifest.read_text(encoding="utf-8"))
        for group in manifest.values():
            for row in group:
                mods[Path(row.get("filename") or row["file"]).stem] = row["slug"]
        for corpus_path in args.corpus:
            if corpus_path.name not in manifest:
                parser.error(f"corpus has no group in the supplied manifest: {corpus_path.name}")
            for row in manifest[corpus_path.name]:
                stem = Path(row.get("filename") or row["file"]).stem
                expected = corpus_path / (stem + (".jar" if args.probe else ".json"))
                if not expected.is_file():
                    parser.error(f"manifest input is missing: {expected}")
    inputs = [(path, "") for path in args.plans] + [(path, path.name) for path in args.corpus]
    plans = []
    for path, corpus in inputs:
        plans.extend(_payload_paths([path], args.probe.resolve() if args.probe else None, corpus, mods))
    ledger = json.loads(args.ledger.read_text(encoding="utf-8"))
    port_map = args.port_map or (args.root / "tools/port_map")
    hooks = args.hooks or (args.root / "native-hooks.json")
    if args.port_map and not port_map.is_dir():
        parser.error(f"port map directory does not exist: {port_map}")
    for required in (hooks, args.root / "crates/horizon-native-java/src/lib.rs",
                     args.root / "crates/horizon-native-java/src/hook_shapes.rs", args.root / "mod/src/game_hooks.rs"):
        if not required.is_file():
            parser.error(f"hook catalogue input does not exist: {required}")
    verdicts = read_verdicts(port_map) if port_map.is_dir() else {}
    sites = load_hook_sites(args.root, hooks)
    if not sites:
        parser.error("no GameHookSite mappings could be read from the hook catalogue")
    result = analyze(plans, ledger, sites, verdicts)
    result["inputs"] = {"ledger": str(args.ledger), "port_map": str(port_map) if port_map.is_dir() else None,
                        "port_verdicts": len(verdicts), "manifest": str(args.manifest) if args.manifest else None,
                        "root": str(args.root)}
    if args.json_output:
        args.json_output.write_text(json.dumps(result, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    report = render_markdown(result)
    if args.output:
        args.output.write_text(report, encoding="utf-8")
    else:
        print(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
