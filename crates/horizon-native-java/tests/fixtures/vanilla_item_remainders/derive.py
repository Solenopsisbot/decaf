"""Derive every 26.3 vanilla item's initial `Item.craftingRemainingItem` from pinned game jars.

usage: python3 -IB derive.py 26.3.jar vanilla_item_ids_java25.txt [extracted-server.jar]   (table on stdout, evidence on stderr)

Reads class files only and runs no game code. Each `check` is one step of the argument in README.md;
the first that fails stops the run, so no table is printed from bytecode of another shape.
"""
import hashlib
import os
import sys
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from classfile import ClassFile

SERVER_SHA256 = 'a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6'
JAR_SHA256 = '4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d'
PKG = 'net/minecraft/world/item/'
ITEM, PROPS, ITEMS, TEMPLATE = PKG + 'Item', PKG + 'Item$Properties', PKG + 'Items', PKG + 'ItemStackTemplate'
IDS = 'net/minecraft/references/ItemIds'
KEY = 'Lnet/minecraft/resources/ResourceKey;'
FIELD, SETTER = 'craftingRemainingItem', 'craftRemainder'
T, P, I = f'L{TEMPLATE};', f'L{PROPS};', f'L{ITEM};'
GETSTATIC, PUTSTATIC, GETFIELD, PUTFIELD = 0xb2, 0xb3, 0xb4, 0xb5
VIRTUAL, SPECIAL, STATIC, DYNAMIC, NEW, DUP, LDC = 0xb6, 0xb7, 0xb8, 0xba, 0xbb, 0x59, (0x12, 0x13)
ALOAD0, ALOAD1, ALOAD2, ARETURN = 0x2a, 0x2b, 0x2c, 0xb0


def check(ok, what):
    if not ok:
        raise SystemExit(f'refused: {what}')


def body(cls, name, desc):
    found = [m for m in cls.methods if m[1:3] == (name, desc)]
    check(len(found) == 1, f'{cls.name}.{name}{desc} is declared once')
    return list(cls.code(found[0][3]))


def ops(ins):
    return [(op, arg) for _, op, arg in ins]


def derive(classes, universe):
    """`classes` maps each class entry of the jar to its bytes."""
    # 1. Only these classes hold either name, in any form: member reference, method handle or string.
    holders = lambda word: {n for n, d in classes.items() if word.encode() in d}
    check(holders(FIELD) == {ITEM, PROPS}, 'only Item and Item$Properties name the field')
    check(holders(SETTER) == {PROPS, ITEMS}, 'only Item$Properties and Items name craftRemainder')

    # 2. Item's field is private final and written once, from the Properties field.
    item, props, items = (ClassFile(classes[n]) for n in (ITEM, PROPS, ITEMS))
    declared = lambda c: [(acc, d) for acc, n, d, _ in c.fields if n == FIELD]
    check(declared(item) == [(0x12, T)], 'Item.craftingRemainingItem is private final')
    check(declared(props) == [(0x02, T)], 'Item$Properties.craftingRemainingItem is private')
    uses = lambda c: [(m[1], m[2], op, arg) for m in c.methods for _, op, arg in c.code(m[3])
                      if isinstance(arg, tuple) and FIELD in arg]
    check(uses(item) == [('<init>', f'({P})V', GETFIELD, (PROPS, FIELD, T)),
                         ('<init>', f'({P})V', PUTFIELD, (ITEM, FIELD, T)),
                         ('getCraftingRemainder', f'(){T}', GETFIELD, (ITEM, FIELD, T))], 'uses in Item')
    ctor = ops(body(item, '<init>', f'({P})V'))
    at = ctor.index((GETFIELD, (PROPS, FIELD, T)))
    check(ctor[at - 2:at + 2] == [(ALOAD0, None), (ALOAD1, None), (GETFIELD, (PROPS, FIELD, T)),
                                  (PUTFIELD, (ITEM, FIELD, T))], 'Item.<init> copies the Properties field')

    # 3. The Properties field stays null unless craftRemainder runs; no subclass can change that.
    check(uses(props) == [(SETTER, f'({T}){P}', PUTFIELD, (PROPS, FIELD, T))], 'uses in Item$Properties')
    check(all(ClassFile(d).super != PROPS for d in classes.values() if PROPS.encode() in d),
          'Item$Properties has no subclass')
    check(ops(body(props, SETTER, f'({T}){P}')) == [
        (ALOAD0, None), (ALOAD1, None), (PUTFIELD, (PROPS, FIELD, T)), (ALOAD0, None), (ARETURN, None)],
        'craftRemainder(ItemStackTemplate) stores its argument')
    check(ops(body(props, SETTER, f'({I}){P}')) == [
        (ALOAD0, None), (NEW, TEMPLATE), (DUP, None), (ALOAD1, None), (SPECIAL, (TEMPLATE, '<init>', f'({I})V')),
        (VIRTUAL, (PROPS, SETTER, f'({T}){P}')), (ARETURN, None)], 'craftRemainder(Item) wraps its argument')
    template = ClassFile(classes[TEMPLATE])
    check(ops(body(template, '<init>', f'({I})V'))[3:5] == [
        (0x04, None), (GETSTATIC, ('net/minecraft/core/component/DataComponentPatch', 'EMPTY',
                                   'Lnet/minecraft/core/component/DataComponentPatch;'))],
        'ItemStackTemplate(Item) is count 1 with an empty patch')

    # 4. Every craftRemainder call is in Items.<clinit>, which has no branch.
    # No method handle or lambda names it, so an instruction is the only way to reach it.
    check(not [c for i, c in enumerate(items.cp) if c and c[0] == 15 and SETTER in items.const(i)[2]],
          'no method handle to craftRemainder')
    called_in = {m[1] for m in items.methods for _, _, arg in items.code(m[3])
                 if isinstance(arg, tuple) and SETTER in arg}
    check(called_in == {'<clinit>'}, 'craftRemainder is called from <clinit> only')
    clinit = [m for m in items.methods if m[1] == '<clinit>'][0]
    code = list(items.code(clinit[3]))
    check(not [op for _, op, _ in code[:-1] if 0x99 <= op <= 0xb1 or op >= 0xc6 or op == 0xbf], 'straight-line')

    # 5. One statement per static field: `FIELD = registerItem(ItemIds.FIELD, ..., properties)`.
    ids = ops(body(ClassFile(classes[IDS]), '<clinit>', '()V'))
    literal = {}
    for i, (op, arg) in enumerate(ids):
        if op == PUTSTATIC and ids[i - 1] == (STATIC, (IDS, 'create', f'(Ljava/lang/String;){KEY}')):
            check(ids[i - 2][0] in LDC, 'ItemIds.create takes a literal')
            literal[arg[1]] = 'minecraft:' + ids[i - 2][1]
    check([x for x in ops(body(ClassFile(classes[IDS]), 'create', f'(Ljava/lang/String;){KEY}'))][2] ==
          (STATIC, ('net/minecraft/resources/Identifier', 'withDefaultNamespace',
                    '(Ljava/lang/String;)Lnet/minecraft/resources/Identifier;')), 'ItemIds.create namespace')
    statements, start = {}, 0
    for i, (_, op, arg) in enumerate(code):
        if op == PUTSTATIC:
            check(arg[1] not in statements, f'{arg[1]} is stored once')
            statements[arg[1]] = code[start:i + 1]
            start = i + 1

    def registered(field):
        s = statements[field]
        check(s[0][1:] == (GETSTATIC, (IDS, field, KEY)), f'{field} is registered under ItemIds.{field}')
        check(s[-2][1] == STATIC and s[-2][2][:2] == (ITEMS, 'registerItem'), f'{field} uses registerItem')
        check(literal[field] in universe, f'{literal[field]} is a registered item')
        return literal[field]

    remainders = {}
    for field, s in statements.items():
        calls = [i for i, x in enumerate(s) if x[2] == (PROPS, SETTER, f'({I}){P}')]
        if not calls:
            continue
        check(len(calls) == 1 and [x[2] for x in s if x[1] == NEW] == [PROPS], f'{field}: one new Properties')
        i = calls[0]
        check(ops(s[i - 4:i - 1]) == [(NEW, PROPS), (DUP, None), (SPECIAL, (PROPS, '<init>', '()V'))],
              f'{field}: craftRemainder is called on it')
        check(s[i - 1][1] == GETSTATIC and s[i - 1][2][0::2] == (ITEMS, I), f'{field}: remainder is an Items field')
        source = s[i - 1][2][1]
        check(statements[source][-1][0] < s[0][0], f'{field}: {source} is already registered')
        # The factory passes that Properties to Item.<init>: `Item::new`, or a BucketItem lambda.
        made = [x[2][1] for x in s if x[1] == DYNAMIC]
        if made:
            target = items.const(items.bootstrap[made[0]][1][1])[2]
            made_by = ops(body(items, *target[1:]))
            check(made_by[0] == (NEW, PKG + 'BucketItem') and made_by[-3][0] == ALOAD0
                  and made_by[-2] == (SPECIAL, (PKG + 'BucketItem', '<init>',
                                                f'(Lnet/minecraft/world/level/material/Fluid;{P})V')),
                  f'{field}: lambda builds a BucketItem from its argument')
            check(ops(body(ClassFile(classes[PKG + 'BucketItem']), '<init>', made_by[-2][1][2]))[:3] == [
                (ALOAD0, None), (ALOAD2, None), (SPECIAL, (ITEM, '<init>', f'({P})V'))], 'BucketItem.<init>')
        else:
            check(s[-2][2][2] == f'({KEY}{P}){I}', f'{field}: registerItem(key, properties)')
            plain = [x[2][1] for x in items.code([m for m in items.methods if m[1:3] == (
                'registerItem', s[-2][2][2])][0][3]) if x[1] == DYNAMIC]
            check([items.const(items.bootstrap[b][1][1])[2] for b in plain] == [(ITEM, '<init>', f'({P})V')],
                  'registerItem(key, properties) uses Item::new')
        remainders[registered(field)] = registered(source)
        print(f'Items.<clinit> {s[i][0]}: {registered(field)} -> {registered(source)}', file=sys.stderr)
    total = sum(1 for _, _, a in code if isinstance(a, tuple) and SETTER in a)
    check(total == len(remainders), 'every craftRemainder call became a row')

    # 6. The two items BCLib asks about, by their own statements.
    for field in ('POTION', 'GLASS_BOTTLE'):
        s = statements[field]
        check(registered(field) not in remainders and SETTER not in str(s), f'{field} has no remainder')
        print(f'Items.<clinit> {s[0][0]}..{s[-1][0]}: {registered(field)} -> null', file=sys.stderr)
    return remainders


def main(jar, ids, server=None):
    with open(jar, 'rb') as f:
        check(hashlib.file_digest(f, 'sha256').hexdigest() == JAR_SHA256, 'the jar is the pinned 26.3 client')
    with open(ids, encoding='utf-8') as f:
        universe = f.read().split()
    with zipfile.ZipFile(jar) as z:
        names = z.namelist()
        # The Java 25 registry capture has exactly one id per item definition in the jar.
        base = 'assets/minecraft/items/'
        check(universe == sorted('minecraft:' + n[len(base):-5] for n in names
                                 if n.startswith(base) and n.endswith('.json')), 'registry capture matches the jar')
    # The server has no item model assets. Always verify that list on the pinned
    # client, then examine every class of the requested side independently.
    if server is not None:
        with open(server, 'rb') as f:
            check(hashlib.file_digest(f, 'sha256').hexdigest() == SERVER_SHA256, 'the extracted server is pinned')
    with zipfile.ZipFile(server if server is not None else jar) as z:
        names = z.namelist()
        relevant = {}
        words = (FIELD.encode(), SETTER.encode(), PROPS.encode())
        for n in names:
            if n.endswith('.class'):
                data = z.read(n)
                if n[:-6] in (TEMPLATE, IDS) or any(w in data for w in words):
                    relevant[n[:-6]] = data
    remainders = derive(relevant, set(universe))
    for i in universe:
        print(i, remainders.get(i, 'null'), sep='\t')


if __name__ == '__main__':
    main(*sys.argv[1:])
