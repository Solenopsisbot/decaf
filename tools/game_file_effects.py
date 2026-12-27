#!/usr/bin/env python3
"""Compute file-effect proofs from a local dedicated-server jar, without loading its classes.

The compact output contains only positive proofs and their transitive method dependencies. All
missing entries mean may-touch. --explain writes the first blocker for each method.

Two rules follow the JVM specification rather than the bytecode's symbolic names (w1220 P5 stage 2):

- A method a symbolic reference names but its class does not declare resolves as JVMS 5.4.3.3 /
  5.4.3.4 say: the class, its superclasses, then exactly one superinterface declaration. A
  resolution that leaves the jar, or finds more than one interface candidate, blocks.
- An instance method (not a constructor) depends on no initializer of its own class: a receiver
  exists only once its class and every superclass are initialized, and an interface whose
  instance method has a body is initialized with every class that implements it (JVMS 5.5).
  Constructors and static methods keep their class's initializer: the `new` or `invokestatic`
  that reaches them is what initializes it.

Open virtual dispatch on a class (not an interface) is a dispatch condition `@Class#method(desc)`
rather than a block (w1220 P5 stage 2, class-hierarchy dispatch). Only --conditions writes the
members that need one, with their condition rows: decaf-hotspot cannot check a condition yet and
refuses such data, so by default a member with a condition is left out, exactly as if the
dispatch blocked. The closure takes every
concrete declaration in the jar's subtype cone, and the condition stands for the rest: overrides
outside the jar. A v3 row `@Class#method(desc)<TAB>S1,S2,...` lists Class and its subtypes in the
jar, so the runtime can veto it for a Mixin that changes or adds that method on any of them, and
it holds at a call only while no loaded non-server class under Class declares that method (a
receiver is an object that exists, so its class is loaded). Selection (JVMS 5.4.6) of a method
that resolved in a class always finds a declaration in the receiver's class chain, so interface
bodies are never selected and abstract ones only throw. Interface dispatch still blocks: lambdas
and proxies implement interfaces without a class file.

Classes outside the server jar can join the closure (--jdk, an extracted java.base; and the
libraries a server bundle carries). They are pinned by class bytes, not by the server hash: a
closure lists `!Class` for each one it runs, names or resolves through, with its supertypes, and
a v3 row `!Class<TAB>sha256` gives the bytes it was read from. Only calls that select exactly one
body may enter them (static, special, final or private): their subtypes are not a closed world.
A class two inputs carry, or a multi-release library versions, is left out, so a call to it
blocks.

Three more selections are exact, so they do not block either:

- `invokespecial` of a superclass method selects from the direct superclass of the caller, and
  of a direct superinterface's method selects that declaration (JVMS 6.5 invokespecial).
- An `invokedynamic` whose bootstrap is LambdaMetafactory (with --jdk) only makes a function
  object: no implementation body runs, and the instance initializes the interface it implements
  and that interface's superinterfaces (JVMS 5.5). One whose bootstrap is StringConcatFactory
  joins primitives and strings only; any other argument type would call its toString, so it
  blocks. Neither writes a class file unless the launch sets a JDK dump property, which the
  declared launch does not.
- A finalizer runs later, on the finalizer thread, never inside the call. A class that declares
  one depends on its body, like a method, instead of blocking outright (java.lang.Enum's is empty
  and final).
"""
import argparse
from collections import defaultdict, deque
import hashlib
import io
from pathlib import Path
import zipfile

from fabric_api_audit import read_class

PRIVATE, STATIC, FINAL, INTERFACE, ABSTRACT = 2, 8, 16, 0x200, 0x400
OBJECT = 'java/lang/Object'
INIT = '<clinit>()V'


def read_server(path):
    data = path.read_bytes()
    with zipfile.ZipFile(io.BytesIO(data)) as jar:
        children = [n for n in jar.namelist() if n.startswith('META-INF/versions/') and n.endswith('.jar')]
        if children:
            if len(children) != 1:
                raise ValueError('ambiguous server bundle')
            data = jar.read(children[0])
    classes = {}
    with zipfile.ZipFile(io.BytesIO(data)) as jar:
        for entry in jar.infolist():
            if not entry.filename.endswith('.class'):
                continue
            c = read_class(jar.read(entry))
            name = c['name']
            if entry.filename != name + '.class' or name in classes:
                raise ValueError(f'ambiguous class {entry.filename}')
            classes[name] = c
    return hashlib.sha256(data).hexdigest(), classes


def read_externals(server, jdk):
    """Classes outside the server jar, as {name: (class, sha256 of its bytes)}: the libraries
    in a server bundle's META-INF/libraries, and the classes of an extracted java.base."""
    found, dropped = {}, set()

    def add(name, data, where):
        c = read_class(data)
        if c is None or c['name'] != name:
            raise ValueError(f'unreadable class {where}')
        if name in found or name in dropped:
            found.pop(name, None)
            dropped.add(name)
        else:
            found[name] = c, hashlib.sha256(data).hexdigest()

    with zipfile.ZipFile(server) as bundle:
        for lib in sorted(n for n in bundle.namelist()
                          if n.startswith('META-INF/libraries/') and n.endswith('.jar')):
            with zipfile.ZipFile(io.BytesIO(bundle.read(lib))) as jar:
                names = jar.namelist()
                for n in names:
                    if n.startswith('META-INF/versions/') and n.endswith('.class'):
                        # A multi-release variant may be what loads: leave the class out.
                        dropped.add(n.split('/', 3)[3][:-len('.class')])
                for n in names:
                    if n.endswith('.class') and not n.startswith('META-INF/') and n != 'module-info.class':
                        add(n[:-len('.class')], jar.read(n), lib + '!' + n)
    if jdk:
        root = jdk / 'java.base'
        for path in sorted(root.rglob('*.class')):
            name = path.relative_to(root).as_posix()[:-len('.class')]
            if name != 'module-info':
                add(name, path.read_bytes(), path)
    for name in dropped:
        found.pop(name, None)
    return found


def parents(c):
    return [p for p in [c['super'], *c['interfaces']] if p and p != OBJECT]


def graph(classes, external=frozenset()):
    """Nodes are (owner, name+descriptor), including a synthetic init node per class and a
    condition node ('@' + class, name+descriptor) per open class dispatch. Answers the edges,
    the first blocker per blocked node, each condition's class with its subtypes, and the
    outside classes each node names (module docs)."""
    descendants = defaultdict(set)
    for owner in classes:
        work = [owner]
        while work:
            base = work.pop()
            if base in classes and owner not in descendants[base]:
                descendants[base].add(owner)
                work.extend(parents(classes[base]))

    def virtual_targets(base, signature):
        # An interface implementor can inherit a body from a superclass
        # that is not itself an implementor. Include those declarations too.
        seen = set()
        work = list(descendants[base])
        while work:
            sub = work.pop()
            if sub in seen or sub not in classes:
                continue
            seen.add(sub)
            if signature in classes[sub]['methods']:
                yield sub, signature
            else:
                work.extend(parents(classes[sub]))

    def resolve(target, signature):
        """JVMS 5.4.3.3 / 5.4.3.4 for a symbolic reference to `signature` in `target`: answers
        (declaring class, None), or (None, why) when resolution leaves the jar or is ambiguous."""
        chain = target
        while chain != OBJECT:
            if chain not in classes:
                return None, 'external supertype ' + chain
            if signature in classes[chain]['methods']:
                return chain, None
            chain = classes[chain]['super'] or OBJECT
        # Superinterfaces of the class and of every superclass, transitively. Only instance
        # declarations are inherited (static and private interface methods are not). Exactly one
        # candidate is used; maximally-specific selection among several is not modelled.
        found, work, visited = set(), [target], set()
        while work:
            c = work.pop()
            if c in visited or c == OBJECT:
                continue
            visited.add(c)
            if c not in classes:
                return None, 'external supertype ' + c
            m = classes[c]['methods'].get(signature)
            if (c != target and classes[c]['access'] & INTERFACE and m is not None
                    and not m['access'] & (STATIC | PRIVATE)):
                found.add(c)
            work.extend(parents(classes[c]))
        if len(found) == 1:
            return found.pop(), None
        why = 'ambiguous' if found else 'unresolved'
        return None, f'{why} inherited member {target}#{signature}'

    conditions = {}

    def class_dispatch(base, signature):
        """The condition node for open dispatch of `signature` on class `base`, and the concrete
        class declarations it can select in the jar (module docs)."""
        node = '@' + base, signature
        edges.setdefault(node, set())
        conditions[node] = sorted(descendants[base] | {base})
        return node, {(o, s) for o, s in virtual_targets(base, signature)
                      if not classes[o]['access'] & INTERFACE
                      and not classes[o]['methods'][s]['access'] & ABSTRACT}

    def super_selection(owner, target, resolved, signature):
        """JVMS 6.5 invokespecial selection for a non-constructor `target#signature` named in
        `owner`: the declaring class it runs, or None when that is not exact in the jar."""
        if classes[target]['access'] & INTERFACE:
            # Interface.super.m(): a direct superinterface, and its own non-abstract body.
            if target in classes[owner]['interfaces'] and resolved == target:
                if not classes[target]['methods'][signature]['access'] & ABSTRACT:
                    return target
            return None
        chain = classes[owner]['super']
        while chain and chain != OBJECT and chain != target:
            chain = classes[chain]['super'] if chain in classes else None
        if chain != target:
            return None  # not a superclass: leave it blocked
        found, _ = resolve(classes[owner]['super'], signature)
        if found is None or classes[found]['methods'][signature]['access'] & ABSTRACT:
            return None
        return found

    def indy(handle, desc, deps, named):
        """Admits a LambdaMetafactory or primitive/string StringConcatFactory call site (module
        docs) by adding what it initializes to `deps` and its JDK class to `named`, or answers
        why it blocks."""
        if handle is None or handle[0] != 6 or handle[1] not in external:
            return 'invokedynamic'
        owner, name = handle[1], handle[2]
        if owner == 'java/lang/invoke/LambdaMetafactory' and name in ('metafactory', 'altMetafactory'):
            iface = desc[desc.index(')') + 2:-1]
            if not desc.endswith(';') or iface not in classes:
                return 'invokedynamic of an outside interface'
            named.add(owner)
            if iface in external:
                named.add(iface)
            deps.add((iface, INIT))
            return None
        if owner == 'java/lang/invoke/StringConcatFactory' and name in ('makeConcat', 'makeConcatWithConstants'):
            args, i = desc[1:desc.index(')')], 0
            while i < len(args):
                if args[i] in 'ZBCSIJFD':
                    i += 1
                elif args.startswith('Ljava/lang/String;', i):
                    i += len('Ljava/lang/String;')
                else:
                    return 'invokedynamic string concatenation of an object'
            named.add(owner)
            return None
        return 'invokedynamic'

    edges, blocked, names, rows = {}, {}, defaultdict(set), {}
    for owner, c in classes.items():
        init = owner, INIT
        edges[init] = set()
        for parent in parents(c):
            if parent in classes:
                # Also visit interfaces without defaults. Extra visits only cost proofs.
                edges[init].add((parent, INIT))
            else:
                blocked[init] = 'external supertype ' + parent
        if 'finalize()V' in c['methods']:
            edges[init].add((owner, 'finalize()V'))
        for sig, m in c['methods'].items():
            node = owner, sig
            deps = edges.setdefault(node, set())
            # An instance method's own class is initialized before it can run (module docs).
            if node != init and (m['access'] & STATIC or m['name'] == '<init>'):
                deps.add(init)
            if not m['refs']:
                blocked[node] = 'native, abstract or missing code'
                continue
            refs = m['refs']
            # The bridge key has no exact receiver class. A skipped call need
            # not execute the rewritten override, so open dispatch is a veto.
            if (not m['access'] & (STATIC | PRIVATE | FINAL) and not c['access'] & FINAL
                    and m['name'] != '<init>'):
                # A counted call keyed by this member may stand for an override's body, so its
                # row (only) also takes the subtype cone: a row node ('%' + owner, sig). A caller
                # that reaches the member exactly (invokespecial, a closed receiver) runs just
                # this body, and open dispatch is handled at its own call site.
                row = '%' + owner, sig
                edges[row] = {node}
                rows[node] = row
                if c['access'] & INTERFACE or owner in external:
                    blocked[row] = 'open receiver'
                else:
                    condition, bodies = class_dispatch(owner, sig)
                    edges[row].add(condition)
                    edges[row].update(bodies)
            if refs.get('opaque'):
                blocked[node] = refs['opaque']
            for (_, desc, _), handle in zip(refs['indy'], refs.get('indy_bootstrap') or [None] * len(refs['indy'])):
                why = indy(handle, desc, deps, names[node])
                if why:
                    blocked[node] = why
            active = list(refs['new'])
            for kind, target, _ in refs['fld']:
                if kind in ('getstatic', 'putstatic'):
                    active.append(target)
            names[node].update(t for t in active if t in external)
            for target in active:
                if target not in classes:
                    blocked[node] = 'external initialization ' + target
                else:
                    deps.add((target, INIT))
            for kind, target, name, desc in refs['inv']:
                if (kind, target, name, desc) == ('special', OBJECT, '<init>', '()V'):
                    continue  # Object's empty Java constructor.
                nd = name + desc
                key = target + '#' + nd
                if target in external:
                    names[node].add(target)
                if target not in classes:
                    blocked[node] = 'external call ' + key
                    continue
                resolved = target
                if nd not in classes[target]['methods']:
                    if name == '<init>':
                        blocked[node] = 'unresolved inherited member ' + key
                        continue
                    resolved, why = resolve(target, nd)
                    if resolved is None:
                        blocked[node] = why
                        continue
                declared = classes[resolved]['methods'][nd]
                closed = classes[target]['access'] & FINAL or declared['access'] & (FINAL | PRIVATE)
                if (kind == 'virtual' and not closed and not classes[target]['access'] & INTERFACE
                        and not classes[resolved]['access'] & INTERFACE and target not in external):
                    # Class-hierarchy dispatch (module docs): an abstract resolved
                    # declaration is never run, so only the cone's bodies count.
                    condition, bodies = class_dispatch(target, nd)
                    deps.add(condition)
                    deps.update(bodies)
                    if not declared['access'] & ABSTRACT:
                        deps.add((resolved, nd))
                    continue
                deps.add((resolved, nd))
                if kind in ('virtual', 'interface'):
                    # Every declaration in the subtype cone, including bridge
                    # methods. Interfaces and non-final virtual dispatch also
                    # admit overrides outside the jar, even if the cone is empty.
                    deps.update(virtual_targets(target, nd))
                    if not closed:
                        blocked[node] = 'open dispatch ' + key
                elif kind == 'special' and name != '<init>' and target != owner:
                    selected = super_selection(owner, target, resolved, nd)
                    if selected is None:
                        blocked[node] = 'unresolved super dispatch ' + key
                    else:
                        deps.add((selected, nd))
    return edges, blocked, conditions, names, rows


def classify(classes, external=frozenset()):
    """Answers (rows, conditions): one (key, first blocker or None, closure) row per node, and
    each condition node's key with its class and subtypes. A closure lists `!Class` for each
    outside class it depends on (module docs)."""
    edges, blocked, conditions, names, row_nodes = graph(classes, external)

    def lineage(owners):
        # An outside class's supertypes decide its resolution and initialization.
        seen, work = set(), list(owners)
        while work:
            c = work.pop()
            if c in external and c not in seen:
                seen.add(c)
                work.extend(parents(classes[c]))
        return seen
    # Propagate a concrete witness backwards. Recursion alone proves nothing:
    # any opaque edge in a strongly connected component blocks the whole cycle.
    callers = defaultdict(list)
    for source, targets in edges.items():
        for target in targets:
            callers[target].append(source)
    pending = deque(sorted(blocked))
    while pending:
        target = pending.popleft()
        for source in callers[target]:
            if source not in blocked:
                blocked[source] = 'via ' + '#'.join(target)
                pending.append(source)
    rows = []
    for node in sorted(edges):
        if node[0].startswith('%'):
            continue
        # A member's row is its row node when it has one (an open receiver, see graph).
        row = row_nodes.get(node, node)
        touched = set()
        # Outside classes never get rows of their own, so their closures are not needed.
        if row not in blocked and node[0] not in external and node not in conditions:
            seen, work = set(), [row]
            while work:
                target = work.pop()
                if target not in seen:
                    seen.add(target)
                    if target != row or row == node:
                        touched.add('#'.join(target))
                    work.extend(edges[target])
            outside = set(names[node]).union(*(names[t] for t in seen))
            outside.update(t[0] for t in seen if t[0] in external)
            touched.update('!' + c for c in lineage(outside))
        rows.append(('#'.join(node), blocked.get(node) or blocked.get(row), sorted(touched)))
    return rows, {'#'.join(node): subtypes for node, subtypes in conditions.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--server', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--explain', type=Path)
    parser.add_argument('--jdk', type=Path, help='an extracted java.base (jimage extract --dir)')
    parser.add_argument('--conditions', action='store_true',
                        help='also write members that need a dispatch condition (module docs)')
    args = parser.parse_args()
    sha, classes = read_server(args.server)
    outside = {n: v for n, v in read_externals(args.server, args.jdk).items() if n not in classes}
    for name, (c, _) in outside.items():
        classes[name] = c
    rows = ['game-file-effects-v3\t' + sha]
    explanations = []
    nodes, conditions = classify(classes, frozenset(outside))
    used, pinned = set(), set()
    for key, reason, touched in nodes:
        if (reason is None and not key.endswith('#' + INIT) and key not in conditions
                and key.split('#')[0] not in outside
                and (args.conditions or not any(t in conditions for t in touched))):
            rows.append(key + '\t' + ','.join(touched))
            used.update(t for t in touched if t in conditions)
            pinned.update(t[1:] for t in touched if t.startswith('!'))
        if args.explain:
            # Include synthetic init nodes so every propagated witness resolves.
            explanations.append(key + '\t' + (reason or 'inert'))
    # Condition rows follow the members; each lists its class first, then its subtypes.
    for key in sorted(used):
        owner = key[1:key.index('#')]
        rows.append(key + '\t' + ','.join([owner] + [s for s in conditions[key] if s != owner]))
    for name in sorted(pinned):
        rows.append('!' + name + '\t' + outside[name][1])
    inert = len(rows) - 1 - len(used) - len(pinned)
    result = ('\n'.join(rows) + '\n').encode('utf-8')
    args.out.write_bytes(result)
    if args.explain:
        args.explain.write_text('\n'.join(explanations) + '\n', encoding='utf-8')
    print(f'{len(classes)} classes, {inert} inert, {len(used)} conditions, {len(pinned)} pinned outside classes, sha256 {hashlib.sha256(result).hexdigest()}')


if __name__ == '__main__':
    main()
