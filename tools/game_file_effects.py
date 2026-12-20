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
"""
import argparse
from collections import defaultdict, deque
import hashlib
import io
from pathlib import Path
import zipfile

from fabric_api_audit import read_class

PRIVATE, STATIC, FINAL, INTERFACE = 2, 8, 16, 0x200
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


def parents(c):
    return [p for p in [c['super'], *c['interfaces']] if p and p != OBJECT]


def graph(classes):
    """Nodes are (owner, name+descriptor), including a synthetic init node per class."""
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

    edges, blocked = {}, {}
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
            blocked[init] = 'finalizer'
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
                blocked[node] = 'open receiver'
            if refs.get('opaque') or refs['indy']:
                blocked[node] = refs.get('opaque', 'invokedynamic')
            active = list(refs['new'])
            for kind, target, _ in refs['fld']:
                if kind in ('getstatic', 'putstatic'):
                    active.append(target)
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
                deps.add((resolved, nd))
                if kind in ('virtual', 'interface'):
                    # Every declaration in the subtype cone, including bridge
                    # methods. Interfaces and non-final virtual dispatch also
                    # admit overrides outside the jar, even if the cone is empty.
                    deps.update(virtual_targets(target, nd))
                    if not (classes[target]['access'] & FINAL or declared['access'] & (FINAL | PRIVATE)):
                        blocked[node] = 'open dispatch ' + key
                elif kind == 'special' and name != '<init>' and target != owner:
                    blocked[node] = 'unresolved super dispatch ' + key
    return edges, blocked


def classify(classes):
    edges, blocked = graph(classes)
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
    for node in sorted(edges):
        touched = set()
        if node not in blocked:
            seen, work = set(), [node]
            while work:
                target = work.pop()
                if target not in seen:
                    seen.add(target)
                    touched.add('#'.join(target))
                    work.extend(edges[target])
        yield '#'.join(node), blocked.get(node), sorted(touched)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--server', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--explain', type=Path)
    args = parser.parse_args()
    sha, classes = read_server(args.server)
    rows = ['game-file-effects-v2\t' + sha]
    explanations = []
    for key, reason, touched in classify(classes):
        if reason is None and not key.endswith('#' + INIT):
            rows.append(key + '\t' + ','.join(touched))
        if args.explain:
            # Include synthetic init nodes so every propagated witness resolves.
            explanations.append(key + '\t' + (reason or 'inert'))
    result = ('\n'.join(rows) + '\n').encode('utf-8')
    args.out.write_bytes(result)
    if args.explain:
        args.explain.write_text('\n'.join(explanations) + '\n', encoding='utf-8')
    print(f'{len(classes)} classes, {len(rows)-1} inert, sha256 {hashlib.sha256(result).hexdigest()}')


if __name__ == '__main__':
    main()
