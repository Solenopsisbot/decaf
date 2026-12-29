"""Minimal class-file reader: constant pool, fields, methods, Code, linear disassembly."""
import struct

FIXED = {}
for op in range(256): FIXED[op] = 0
for op in (0x10, 0x12, 0xbc, *range(0x15, 0x1a), *range(0x36, 0x3b), 0xa9): FIXED[op] = 1
for op in (0x11, 0x13, 0x14, 0x84, *range(0x99, 0xa9), *range(0xb2, 0xb9), 0xbb, 0xbd, 0xc0, 0xc1, 0xc6, 0xc7): FIXED[op] = 2
FIXED[0xc5] = 3
for op in (0xb9, 0xba, 0xc8, 0xc9): FIXED[op] = 4


class ClassFile:
    def __init__(self, data):
        self.d = data
        assert self.u4(0) == 0xCAFEBABE
        n = self.u2(8); p = 10; cp = [None] * n; i = 1
        while i < n:
            t = data[p]
            if t == 1:
                l = self.u2(p + 1); cp[i] = (1, data[p + 3:p + 3 + l].decode('utf-8', 'replace')); p += 3 + l
            elif t in (3, 4): cp[i] = (t, struct.unpack('>i' if t == 3 else '>f', data[p + 1:p + 5])[0]); p += 5
            elif t in (5, 6): cp[i] = (t, struct.unpack('>q' if t == 5 else '>d', data[p + 1:p + 9])[0]); p += 9; i += 1
            elif t in (7, 8, 16, 19, 20): cp[i] = (t, self.u2(p + 1)); p += 3
            elif t in (9, 10, 11, 12, 17, 18): cp[i] = (t, self.u2(p + 1), self.u2(p + 3)); p += 5
            elif t == 15: cp[i] = (t, data[p + 1], self.u2(p + 2)); p += 4
            else: raise ValueError(f'constant pool tag {t}')
            i += 1
        self.cp = cp
        self.access = self.u2(p); self.name = self.const(self.u2(p + 2))
        s = self.u2(p + 4); self.super = self.const(s) if s else None
        ni = self.u2(p + 6); p += 8 + 2 * ni
        self.fields, p = self.members(p)
        self.methods, p = self.members(p)
        self.bootstrap = []
        for name, a, l in self.attrs(p)[0]:
            if name == 'BootstrapMethods':
                q = a + 2
                for _ in range(self.u2(a)):
                    k = self.u2(q + 2)
                    self.bootstrap.append((self.u2(q), [self.u2(q + 4 + 2 * j) for j in range(k)])); q += 4 + 2 * k

    def u2(self, p): return struct.unpack_from('>H', self.d, p)[0]
    def u4(self, p): return struct.unpack_from('>I', self.d, p)[0]

    def attrs(self, p):
        out = []; n = self.u2(p); p += 2
        for _ in range(n):
            l = self.u4(p + 2); out.append((self.cp[self.u2(p)][1], p + 6, l)); p += 6 + l
        return out, p

    def members(self, p):
        out = []; n = self.u2(p); p += 2
        for _ in range(n):
            acc, name, desc = self.u2(p), self.cp[self.u2(p + 2)][1], self.cp[self.u2(p + 4)][1]
            at, p = self.attrs(p + 6); out.append((acc, name, desc, at))
        return out, p

    def const(self, i):
        c = self.cp[i]; t = c[0]
        if t in (1, 3, 4, 5, 6): return c[1]
        if t in (7, 8, 16, 19, 20): return self.cp[c[1]][1]
        if t == 12: return (self.cp[c[1]][1], self.cp[c[2]][1])
        if t in (9, 10, 11): return (self.const(c[1]), *self.const(c[2]))
        if t == 15: return ('handle', c[1], self.const(c[2]))
        if t in (17, 18): return ('dynamic', c[1], *self.const(c[2]))

    def code(self, attrs):
        """Yield (pc, opcode, operand); operand is resolved for pool instructions."""
        for name, a, _ in attrs:
            if name != 'Code': continue
            base = a + 8; end = base + self.u4(a + 4); p = base; d = self.d
            while p < end:
                op = d[p]; pc = p - base
                if op in (0xaa, 0xab):
                    q = p + 1 + (3 - pc % 4)
                    size = 12 + 4 * (self.u4(q + 8) - self.u4(q + 4) + 1) if op == 0xaa else 8 + 8 * self.u4(q + 4)
                    yield pc, op, None; p = q + size; continue
                if op == 0xc4:
                    yield pc, op, None; p += 6 if d[p + 1] == 0x84 else 4; continue
                n = FIXED[op]; arg = None
                if op in (0x12,): arg = self.const(d[p + 1])
                elif op in (0x13, 0x14, 0xbb, 0xbd, 0xc0, 0xc1, *range(0xb2, 0xbb)): arg = self.const(self.u2(p + 1))
                elif op == 0x10: arg = struct.unpack_from('>b', d, p + 1)[0]
                elif op == 0x11: arg = struct.unpack_from('>h', d, p + 1)[0]
                elif n == 1: arg = d[p + 1]
                elif n == 2 and op != 0x84: arg = pc + struct.unpack_from('>h', d, p + 1)[0]
                yield pc, op, arg; p += 1 + n
            assert p == end
