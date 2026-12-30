#!/usr/bin/env python3
"""Generate `crates/horizon-native-java/src/game_member_runs_26_3.tsv` from 26.3's jars.

For each game member a model may answer, the table says what vanilla runs to answer it: the
methods it calls, the fields it reads, what writes those fields, and which class initializers it
triggers per JLS 12.4. It holds class, method and field names, jar SHA-256 digests, access bits,
the explicit pure-JDK external allow-list, unconditional-first intrusive-holder constructors, and
edges only. It holds no code, constants or values.

    python3 tools/generate_game_member_runs.py --jar client.jar --jar server-game.jar \\
        --sources crates/horizon-native-java/src --sources crates/decaf-hotspot/src \\
        --output crates/horizon-native-java/src/game_member_runs_26_3.tsv

Pass Mojang's own client and server game jars, never woven ones. `--check` compares with the
committed table instead of writing.

Fail-closed design (walker-closed-4)
------------------------------------
Every place where the walk would otherwise truncate, slice, or guess marks the node "not known
whole" (`u`), so the gate counts it:

* JLS 12.4 `<clinit>` edges: every static method, constructor, and non-`ConstantValue` static
  field has edges to `<clinit>` of its declaring class and (for classes) its superclass chain and
  default-method superinterfaces; non-JDK external superclasses or non-JDK superinterfaces fail
  closed (`u`). Even classes with no vanilla `<clinit>` get a 0-edge `<clinit>` node so Mixin
  `Role::StaticInitializer` and `@Inject("<clinit>")` are always checked.
* No `<clinit>` slicing: a class initializer runs as a whole; if any part of `<clinit>` is `u`,
  every non-`ConstantValue` static field, static method, and constructor of that class is `u`.
* Explicit pure-JDK `NO_CALLBACK_EXTERNAL` dictionary (no wildcards): every entry carries a
  one-line proof that its result is a pure function of its arguments' values (no mutable locale,
  charset, system property, PRNG, or assertion flag) and calls no overridable method of an
  argument's class. The generator emits the exact list into the table so the test verifies the
  actual list.
* Virtual dispatch (`v`): admitted ONLY when the target class is `ACC_FINAL` (non-interface) in
  all jars or the resolved concrete method on a non-interface class is `ACC_FINAL` in all jars
  (and runtime checks no class tweaker marks it `extendable`). Any non-final virtual/interface
  call where a mod subclass could override the target is `u`.
* Mutable external field types: any field whose descriptor names a non-game, non-immutable
  external reference type is `u`. Array fields are checked at run time against `FieldScan`'s
  array-element store scan.
* Intrusive-holder constructors (`intrusive_first`): derived directly from 26.3 bytecode (pure
  stack-push prefix reaching `BuiltInRegistries.<FIELD>.createIntrusiveHolder(this)` before any
  argument dereference or non-`Object.<init>` super call). No hand-written list in Rust.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import re
import struct
import sys
import zipfile
from collections import defaultdict
from pathlib import Path

CAP = 1600
IDENTITY = {
    ("equals", "(Ljava/lang/Object;)Z"),
    ("hashCode", "()I"),
    ("toString", "()Ljava/lang/String;"),
}
PRIMS = set("BCDFIJSZ")

# Immutable JDK static final constants that cannot be modified by mods or call back.
FINAL_JDK_STATIC_FIELDS = {
    ("java/lang/Boolean", "TRUE", "Ljava/lang/Boolean;"),
    ("java/lang/Boolean", "FALSE", "Ljava/lang/Boolean;"),
    ("java/util/Locale", "ROOT", "Ljava/util/Locale;"),
}

# Pure JDK base classes whose `<clinit>` runs no game/mod code and cannot be hooked.
PURE_JDK_SUPERS = {
    "java/lang/Object",
    "java/lang/Record",
    "java/lang/Enum",
}

# Pure JDK interfaces that have no `<clinit>` side effects or mod-hookable default-method init.
PURE_JDK_INTERFACES = {
    "java/io/Serializable",
    "java/lang/AutoCloseable",
    "java/lang/CharSequence",
    "java/lang/Cloneable",
    "java/lang/Comparable",
    "java/lang/Iterable",
    "java/lang/Runnable",
    "java/util/Collection",
    "java/util/Comparator",
    "java/util/Enumeration",
    "java/util/Iterator",
    "java/util/List",
    "java/util/Map",
    "java/util/RandomAccess",
    "java/util/Set",
    "java/util/Spliterator",
    "java/util/function/BiConsumer",
    "java/util/function/BiFunction",
    "java/util/function/BiPredicate",
    "java/util/function/BinaryOperator",
    "java/util/function/BooleanSupplier",
    "java/util/function/Consumer",
    "java/util/function/DoubleConsumer",
    "java/util/function/DoubleFunction",
    "java/util/function/DoublePredicate",
    "java/util/function/DoubleSupplier",
    "java/util/function/DoubleToIntFunction",
    "java/util/function/DoubleToLongFunction",
    "java/util/function/DoubleUnaryOperator",
    "java/util/function/Function",
    "java/util/function/IntBinaryOperator",
    "java/util/function/IntConsumer",
    "java/util/function/IntFunction",
    "java/util/function/IntPredicate",
    "java/util/function/IntSupplier",
    "java/util/function/IntToDoubleFunction",
    "java/util/function/IntToLongFunction",
    "java/util/function/IntUnaryOperator",
    "java/util/function/LongBinaryOperator",
    "java/util/function/LongConsumer",
    "java/util/function/LongFunction",
    "java/util/function/LongPredicate",
    "java/util/function/LongSupplier",
    "java/util/function/LongToDoubleFunction",
    "java/util/function/LongToIntFunction",
    "java/util/function/LongUnaryOperator",
    "java/util/function/ObjDoubleConsumer",
    "java/util/function/ObjIntConsumer",
    "java/util/function/ObjLongConsumer",
    "java/util/function/Predicate",
    "java/util/function/Supplier",
    "java/util/function/ToDoubleBiFunction",
    "java/util/function/ToDoubleFunction",
    "java/util/function/ToIntBiFunction",
    "java/util/function/ToIntFunction",
    "java/util/function/ToLongBiFunction",
    "java/util/function/ToLongFunction",
    "java/util/function/UnaryOperator",
}

# External reference types whose instances are deeply immutable value objects (no in-place mutation).
IMMUTABLE_JDK_TYPES = {
    "java/lang/Boolean",
    "java/lang/Byte",
    "java/lang/Character",
    "java/lang/Class",
    "java/lang/Double",
    "java/lang/Float",
    "java/lang/Integer",
    "java/lang/Long",
    "java/lang/Short",
    "java/lang/String",
    "java/util/Locale",
    "java/util/OptionalDouble",
    "java/util/OptionalInt",
    "java/util/OptionalLong",
}

# Explicit pure-JDK external method allow-list: `(owner, name, descriptor) -> 1-line proof`.
# Every entry MUST be a pure function of its arguments' values (no Locale.getDefault(),
# Charset.defaultCharset(), System.getProperty(), Math.random(), Class.desiredAssertionStatus(),
# ServiceLoader, or global mutable state) and call NO method of an argument's class that a mod
# could override. ZERO wildcard matching.
NO_CALLBACK_EXTERNAL: dict[tuple[str, str, str], str] = {
    # Object / Record / Enum base operations
    ("java/lang/Object", "<init>", "()V"): "No-op root constructor; touches no state and calls nothing.",
    ("java/lang/Object", "getClass", "()Ljava/lang/Class;"): "Final native runtime-class accessor; pure function of receiver identity.",
    ("java/lang/Record", "<init>", "()V"): "Delegates only to Object.<init>(); calls nothing.",
    ("java/lang/Enum", "<init>", "(Ljava/lang/String;I)V"): "Stores final name and ordinal fields only; calls nothing.",
    ("java/lang/Enum", "ordinal", "()I"): "Final method returning final int ordinal field.",
    ("java/lang/Enum", "name", "()Ljava/lang/String;"): "Final method returning final String name field.",
    ("java/lang/Enum", "getDeclaringClass", "()Ljava/lang/Class;"): "Final method inspecting class hierarchy metadata only.",

    # Pure primitive Math / StrictMath (NO Math.random / StrictMath.random!)
    ("java/lang/Math", "abs", "(D)D"): "Pure IEEE-754 double magnitude.",
    ("java/lang/Math", "abs", "(F)F"): "Pure IEEE-754 float magnitude.",
    ("java/lang/Math", "abs", "(I)I"): "Pure 32-bit int absolute value.",
    ("java/lang/Math", "abs", "(J)J"): "Pure 64-bit long absolute value.",
    ("java/lang/Math", "absExact", "(I)I"): "Pure int absolute value throwing ArithmeticException on MIN_VALUE.",
    ("java/lang/Math", "acos", "(D)D"): "Pure trigonometric arccos on double.",
    ("java/lang/Math", "addExact", "(II)I"): "Pure checked int addition.",
    ("java/lang/Math", "addExact", "(JJ)J"): "Pure checked long addition.",
    ("java/lang/Math", "asin", "(D)D"): "Pure trigonometric arcsin on double.",
    ("java/lang/Math", "atan", "(D)D"): "Pure trigonometric arctan on double.",
    ("java/lang/Math", "atan2", "(DD)D"): "Pure two-argument arctan on doubles.",
    ("java/lang/Math", "cbrt", "(D)D"): "Pure cube root on double.",
    ("java/lang/Math", "ceil", "(D)D"): "Pure IEEE-754 ceiling on double.",
    ("java/lang/Math", "clamp", "(DDD)D"): "Pure double clamp; throws IllegalArgumentException on invalid bounds.",
    ("java/lang/Math", "clamp", "(FFF)F"): "Pure float clamp; throws IllegalArgumentException on invalid bounds.",
    ("java/lang/Math", "clamp", "(JII)I"): "Pure long-to-int clamp; throws IllegalArgumentException on invalid bounds.",
    ("java/lang/Math", "copySign", "(DD)D"): "Pure IEEE-754 sign copy on double.",
    ("java/lang/Math", "copySign", "(FF)F"): "Pure IEEE-754 sign copy on float.",
    ("java/lang/Math", "cos", "(D)D"): "Pure trigonometric cosine on double.",
    ("java/lang/Math", "floor", "(D)D"): "Pure IEEE-754 floor on double.",
    ("java/lang/Math", "floorDiv", "(II)I"): "Pure integer floor division.",
    ("java/lang/Math", "floorDiv", "(JJ)J"): "Pure long floor division.",
    ("java/lang/Math", "floorDivExact", "(II)I"): "Pure exact integer floor division.",
    ("java/lang/Math", "floorMod", "(II)I"): "Pure integer floor modulus.",
    ("java/lang/Math", "floorMod", "(JI)I"): "Pure long/int floor modulus.",
    ("java/lang/Math", "floorMod", "(JJ)J"): "Pure long floor modulus.",
    ("java/lang/Math", "hypot", "(DD)D"): "Pure Euclidean norm on doubles.",
    ("java/lang/Math", "log", "(D)D"): "Pure natural logarithm on double.",
    ("java/lang/Math", "log10", "(D)D"): "Pure base-10 logarithm on double.",
    ("java/lang/Math", "log1p", "(D)D"): "Pure log(1+x) on double.",
    ("java/lang/Math", "max", "(DD)D"): "Pure double maximum.",
    ("java/lang/Math", "max", "(FF)F"): "Pure float maximum.",
    ("java/lang/Math", "max", "(II)I"): "Pure int maximum.",
    ("java/lang/Math", "max", "(JJ)J"): "Pure long maximum.",
    ("java/lang/Math", "min", "(DD)D"): "Pure double minimum.",
    ("java/lang/Math", "min", "(FF)F"): "Pure float minimum.",
    ("java/lang/Math", "min", "(II)I"): "Pure int minimum.",
    ("java/lang/Math", "min", "(JJ)J"): "Pure long minimum.",
    ("java/lang/Math", "negateExact", "(I)I"): "Pure checked int negation.",
    ("java/lang/Math", "nextDown", "(D)D"): "Pure IEEE-754 nextDown on double.",
    ("java/lang/Math", "nextUp", "(D)D"): "Pure IEEE-754 nextUp on double.",
    ("java/lang/Math", "pow", "(DD)D"): "Pure power function on doubles.",
    ("java/lang/Math", "powExact", "(II)I"): "Pure checked int power.",
    ("java/lang/Math", "rint", "(D)D"): "Pure IEEE-754 round-to-even on double.",
    ("java/lang/Math", "round", "(D)J"): "Pure double-to-long rounding.",
    ("java/lang/Math", "round", "(F)I"): "Pure float-to-int rounding.",
    ("java/lang/Math", "signum", "(D)D"): "Pure double signum.",
    ("java/lang/Math", "signum", "(F)F"): "Pure float signum.",
    ("java/lang/Math", "sin", "(D)D"): "Pure trigonometric sine on double.",
    ("java/lang/Math", "sqrt", "(D)D"): "Pure IEEE-754 square root on double.",
    ("java/lang/Math", "subtractExact", "(II)I"): "Pure checked int subtraction.",
    ("java/lang/Math", "tan", "(D)D"): "Pure trigonometric tangent on double.",
    ("java/lang/Math", "toIntExact", "(J)I"): "Pure checked long-to-int narrowing.",
    ("java/lang/Math", "toRadians", "(D)D"): "Pure degrees-to-radians multiplication.",
    ("java/lang/StrictMath", "abs", "(I)I"): "Pure 32-bit int absolute value.",
    ("java/lang/StrictMath", "abs", "(D)D"): "Pure IEEE-754 double magnitude.",
    ("java/lang/StrictMath", "sqrt", "(D)D"): "Pure IEEE-754 square root.",

    # Boxed primitives: pure boxing/unboxing/parsing/formatting (NO getInteger/getLong/getBoolean!)
    ("java/lang/Boolean", "booleanValue", "()Z"): "Final class returning final boolean value.",
    ("java/lang/Boolean", "hashCode", "(Z)I"): "Pure boolean hash code (1231/1237).",
    ("java/lang/Boolean", "parseBoolean", "(Ljava/lang/String;)Z"): "Pure case-insensitive ASCII check for 'true' on final String.",
    ("java/lang/Boolean", "toString", "()Ljava/lang/String;"): "Final class returning constant 'true'/'false'.",
    ("java/lang/Boolean", "toString", "(Z)Ljava/lang/String;"): "Pure constant 'true'/'false' from boolean.",
    ("java/lang/Boolean", "valueOf", "(Ljava/lang/String;)Ljava/lang/Boolean;"): "Pure Boolean.TRUE/FALSE from final String.",
    ("java/lang/Boolean", "valueOf", "(Z)Ljava/lang/Boolean;"): "Pure Boolean.TRUE/FALSE from boolean.",

    ("java/lang/Byte", "byteValue", "()B"): "Final class returning final byte value.",
    ("java/lang/Byte", "parseByte", "(Ljava/lang/String;I)B"): "Pure radix parse of final String to byte.",
    ("java/lang/Byte", "toUnsignedInt", "(B)I"): "Pure bitmask (b & 0xff).",
    ("java/lang/Byte", "valueOf", "(B)Ljava/lang/Byte;"): "Pure byte boxing from immutable cache.",

    ("java/lang/Character", "charCount", "(I)I"): "Pure UTF-16 code point width (1 or 2).",
    ("java/lang/Character", "charValue", "()C"): "Final class returning final char value.",
    ("java/lang/Character", "codePointOf", "(Ljava/lang/String;)I"): "Pure Unicode name lookup in static JDK tables on final String.",
    ("java/lang/Character", "isHighSurrogate", "(C)Z"): "Pure UTF-16 range test.",
    ("java/lang/Character", "isISOControl", "(C)Z"): "Pure Unicode control-char range test.",
    ("java/lang/Character", "isLetterOrDigit", "(C)Z"): "Pure Unicode category test from static JDK tables.",
    ("java/lang/Character", "isLowSurrogate", "(C)Z"): "Pure UTF-16 range test.",
    ("java/lang/Character", "isSpaceChar", "(I)Z"): "Pure Unicode space-char test from static JDK tables.",
    ("java/lang/Character", "isSurrogate", "(C)Z"): "Pure UTF-16 range test.",
    ("java/lang/Character", "isValidCodePoint", "(I)Z"): "Pure Unicode range test (0..=0x10FFFF).",
    ("java/lang/Character", "isWhitespace", "(C)Z"): "Pure Unicode whitespace test from static JDK tables.",
    ("java/lang/Character", "isWhitespace", "(I)Z"): "Pure Unicode whitespace test from static JDK tables.",
    ("java/lang/Character", "toCodePoint", "(CC)I"): "Pure UTF-16 surrogate pair bit arithmetic.",
    ("java/lang/Character", "toLowerCase", "(C)C"): "Pure locale-independent Unicode simple lowercase mapping.",
    ("java/lang/Character", "toString", "(C)Ljava/lang/String;"): "Pure 1-char String construction.",
    ("java/lang/Character", "toString", "(I)Ljava/lang/String;"): "Pure 1-codepoint String construction.",
    ("java/lang/Character", "valueOf", "(C)Ljava/lang/Character;"): "Pure char boxing.",

    ("java/lang/Short", "parseShort", "(Ljava/lang/String;I)S"): "Pure radix parse of final String to short.",
    ("java/lang/Short", "reverseBytes", "(S)S"): "Pure 16-bit byte swap.",
    ("java/lang/Short", "shortValue", "()S"): "Final class returning final short value.",
    ("java/lang/Short", "valueOf", "(S)Ljava/lang/Short;"): "Pure short boxing.",

    ("java/lang/Integer", "bitCount", "(I)I"): "Pure popcount on int.",
    ("java/lang/Integer", "byteValue", "()B"): "Final class returning (byte) value.",
    ("java/lang/Integer", "compare", "(II)I"): "Pure signed int comparison.",
    ("java/lang/Integer", "compareUnsigned", "(II)I"): "Pure unsigned int comparison.",
    ("java/lang/Integer", "hashCode", "(I)I"): "Pure identity hash on int.",
    ("java/lang/Integer", "highestOneBit", "(I)I"): "Pure bit manipulation on int.",
    ("java/lang/Integer", "intValue", "()I"): "Final class returning final int value.",
    ("java/lang/Integer", "longValue", "()J"): "Final class returning (long) value.",
    ("java/lang/Integer", "lowestOneBit", "(I)I"): "Pure bit manipulation on int.",
    ("java/lang/Integer", "min", "(II)I"): "Pure int minimum.",
    ("java/lang/Integer", "numberOfLeadingZeros", "(I)I"): "Pure CLZ on int.",
    ("java/lang/Integer", "numberOfTrailingZeros", "(I)I"): "Pure CTZ on int.",
    ("java/lang/Integer", "parseInt", "(Ljava/lang/String;)I"): "Pure base-10 parse of final String.",
    ("java/lang/Integer", "parseInt", "(Ljava/lang/String;I)I"): "Pure radix parse of final String.",
    ("java/lang/Integer", "parseUnsignedInt", "(Ljava/lang/String;I)I"): "Pure unsigned radix parse of final String.",
    ("java/lang/Integer", "remainderUnsigned", "(II)I"): "Pure unsigned int remainder.",
    ("java/lang/Integer", "reverseBytes", "(I)I"): "Pure 32-bit byte swap.",
    ("java/lang/Integer", "toHexString", "(I)Ljava/lang/String;"): "Pure lowercase hex formatting of int.",
    ("java/lang/Integer", "toString", "()Ljava/lang/String;"): "Final class decimal formatting of final int.",
    ("java/lang/Integer", "toString", "(I)Ljava/lang/String;"): "Pure decimal formatting of int.",
    ("java/lang/Integer", "toUnsignedLong", "(I)J"): "Pure zero-extension of int to long.",
    ("java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"): "Pure int boxing.",
    ("java/lang/Integer", "valueOf", "(Ljava/lang/String;)Ljava/lang/Integer;"): "Pure decimal parse and box of final String.",

    ("java/lang/Long", "bitCount", "(J)I"): "Pure popcount on long.",
    ("java/lang/Long", "compare", "(JJ)I"): "Pure signed long comparison.",
    ("java/lang/Long", "compareUnsigned", "(JJ)I"): "Pure unsigned long comparison.",
    ("java/lang/Long", "divideUnsigned", "(JJ)J"): "Pure unsigned long division.",
    ("java/lang/Long", "hashCode", "(J)I"): "Pure bit-xor hash on long.",
    ("java/lang/Long", "highestOneBit", "(J)J"): "Pure bit manipulation on long.",
    ("java/lang/Long", "longValue", "()J"): "Final class returning final long value.",
    ("java/lang/Long", "numberOfLeadingZeros", "(J)I"): "Pure CLZ on long.",
    ("java/lang/Long", "numberOfTrailingZeros", "(J)I"): "Pure CTZ on long.",
    ("java/lang/Long", "parseLong", "(Ljava/lang/String;)J"): "Pure base-10 parse of final String.",
    ("java/lang/Long", "parseLong", "(Ljava/lang/String;I)J"): "Pure radix parse of final String.",
    ("java/lang/Long", "parseUnsignedLong", "(Ljava/lang/String;I)J"): "Pure unsigned radix parse of final String.",
    ("java/lang/Long", "remainderUnsigned", "(JJ)J"): "Pure unsigned long remainder.",
    ("java/lang/Long", "rotateLeft", "(JI)J"): "Pure 64-bit left bit rotation.",
    ("java/lang/Long", "toHexString", "(J)Ljava/lang/String;"): "Pure lowercase hex formatting of long.",
    ("java/lang/Long", "toString", "(J)Ljava/lang/String;"): "Pure decimal formatting of long.",
    ("java/lang/Long", "valueOf", "(J)Ljava/lang/Long;"): "Pure long boxing.",
    ("java/lang/Long", "valueOf", "(Ljava/lang/String;)Ljava/lang/Long;"): "Pure decimal parse and box of final String.",

    ("java/lang/Float", "compare", "(FF)I"): "Pure IEEE-754 total float comparison.",
    ("java/lang/Float", "floatToIntBits", "(F)I"): "Pure IEEE-754 bit conversion with canonical NaN.",
    ("java/lang/Float", "floatValue", "()F"): "Final class returning final float value.",
    ("java/lang/Float", "hashCode", "(F)I"): "Pure floatToIntBits hash.",
    ("java/lang/Float", "intBitsToFloat", "(I)F"): "Pure bit-pattern reinterpretation to float.",
    ("java/lang/Float", "isFinite", "(F)Z"): "Pure IEEE-754 finiteness test.",
    ("java/lang/Float", "isInfinite", "(F)Z"): "Pure IEEE-754 infinity test.",
    ("java/lang/Float", "isNaN", "(F)Z"): "Pure IEEE-754 NaN test.",
    ("java/lang/Float", "parseFloat", "(Ljava/lang/String;)F"): "Pure decimal/hex float parse of final String.",
    ("java/lang/Float", "toString", "(F)Ljava/lang/String;"): "Pure locale-independent float formatting.",
    ("java/lang/Float", "valueOf", "(F)Ljava/lang/Float;"): "Pure float boxing.",
    ("java/lang/Float", "valueOf", "(Ljava/lang/String;)Ljava/lang/Float;"): "Pure parse and box of final String.",

    ("java/lang/Double", "compare", "(DD)I"): "Pure IEEE-754 total double comparison.",
    ("java/lang/Double", "doubleToLongBits", "(D)J"): "Pure IEEE-754 bit conversion with canonical NaN.",
    ("java/lang/Double", "doubleToRawLongBits", "(D)J"): "Pure IEEE-754 raw bit reinterpretation.",
    ("java/lang/Double", "doubleValue", "()D"): "Final class returning final double value.",
    ("java/lang/Double", "floatValue", "()F"): "Final class returning (float) value.",
    ("java/lang/Double", "isFinite", "(D)Z"): "Pure IEEE-754 finiteness test.",
    ("java/lang/Double", "isInfinite", "(D)Z"): "Pure IEEE-754 infinity test.",
    ("java/lang/Double", "isNaN", "(D)Z"): "Pure IEEE-754 NaN test.",
    ("java/lang/Double", "longBitsToDouble", "(J)D"): "Pure bit-pattern reinterpretation to double.",
    ("java/lang/Double", "parseDouble", "(Ljava/lang/String;)D"): "Pure decimal/hex double parse of final String.",
    ("java/lang/Double", "valueOf", "(D)Ljava/lang/Double;"): "Pure double boxing.",

    # String: pure value operations only (NO getBytes, NO 0-arg toLowerCase/toUpperCase, NO intern!)
    ("java/lang/String", "charAt", "(I)C"): "Final class pure char-index read.",
    ("java/lang/String", "codePointAt", "(I)I"): "Final class pure UTF-16 codepoint read.",
    ("java/lang/String", "codePointCount", "(II)I"): "Final class pure UTF-16 codepoint count.",
    ("java/lang/String", "compareTo", "(Ljava/lang/String;)I"): "Final class pure lexicographic char comparison.",
    ("java/lang/String", "endsWith", "(Ljava/lang/String;)Z"): "Final class pure suffix match.",
    ("java/lang/String", "equals", "(Ljava/lang/Object;)Z"): "Final class; checks instanceof String first and never calls arg.equals().",
    ("java/lang/String", "equalsIgnoreCase", "(Ljava/lang/String;)Z"): "Final class pure locale-independent Unicode case-fold equality.",
    ("java/lang/String", "hashCode", "()I"): "Final class pure polynomial hash of UTF-16 code units.",
    ("java/lang/String", "indexOf", "(I)I"): "Final class pure char/codepoint search.",
    ("java/lang/String", "indexOf", "(II)I"): "Final class pure char/codepoint search from index.",
    ("java/lang/String", "indexOf", "(Ljava/lang/String;)I"): "Final class pure substring search.",
    ("java/lang/String", "indexOf", "(Ljava/lang/String;I)I"): "Final class pure substring search from index.",
    ("java/lang/String", "isBlank", "()Z"): "Final class pure Character.isWhitespace scan.",
    ("java/lang/String", "isEmpty", "()Z"): "Final class pure length == 0 check.",
    ("java/lang/String", "lastIndexOf", "(I)I"): "Final class pure reverse char search.",
    ("java/lang/String", "length", "()I"): "Final class pure UTF-16 length.",
    ("java/lang/String", "offsetByCodePoints", "(II)I"): "Final class pure UTF-16 offset arithmetic.",
    ("java/lang/String", "repeat", "(I)Ljava/lang/String;"): "Final class pure string repetition.",
    ("java/lang/String", "replace", "(CC)Ljava/lang/String;"): "Final class pure char substitution.",
    ("java/lang/String", "startsWith", "(Ljava/lang/String;)Z"): "Final class pure prefix match.",
    ("java/lang/String", "startsWith", "(Ljava/lang/String;I)Z"): "Final class pure prefix match from offset.",
    ("java/lang/String", "substring", "(I)Ljava/lang/String;"): "Final class pure suffix slice.",
    ("java/lang/String", "substring", "(II)Ljava/lang/String;"): "Final class pure range slice.",
    ("java/lang/String", "toCharArray", "()[C"): "Final class pure fresh char[] copy.",
    ("java/lang/String", "toLowerCase", "(Ljava/util/Locale;)Ljava/lang/String;"): "Pure function of final String and final immutable Locale; ignores default locale.",
    ("java/lang/String", "toUpperCase", "(Ljava/util/Locale;)Ljava/lang/String;"): "Pure function of final String and final immutable Locale; ignores default locale.",
    ("java/lang/String", "trim", "()Ljava/lang/String;"): "Final class pure <=0x20 trim.",
    ("java/lang/String", "valueOf", "(C)Ljava/lang/String;"): "Pure char-to-String conversion.",
    ("java/lang/String", "valueOf", "(D)Ljava/lang/String;"): "Pure locale-independent double-to-String conversion.",
    ("java/lang/String", "valueOf", "(F)Ljava/lang/String;"): "Pure locale-independent float-to-String conversion.",
    ("java/lang/String", "valueOf", "(I)Ljava/lang/String;"): "Pure decimal int-to-String conversion.",
    ("java/lang/String", "valueOf", "(J)Ljava/lang/String;"): "Pure decimal long-to-String conversion.",
    ("java/lang/String", "valueOf", "(Z)Ljava/lang/String;"): "Pure boolean-to-String conversion.",

    # StringBuilder / StringBuffer (primitive & String overloads only; never Object/CharSequence)
    ("java/lang/StringBuilder", "<init>", "()V"): "Final class empty buffer allocation.",
    ("java/lang/StringBuilder", "<init>", "(I)V"): "Final class sized buffer allocation.",
    ("java/lang/StringBuilder", "<init>", "(Ljava/lang/String;)V"): "Final class initialized from final String.",
    ("java/lang/StringBuilder", "append", "(C)Ljava/lang/StringBuilder;"): "Final class primitive char append.",
    ("java/lang/StringBuilder", "append", "(D)Ljava/lang/StringBuilder;"): "Final class locale-independent double append.",
    ("java/lang/StringBuilder", "append", "(F)Ljava/lang/StringBuilder;"): "Final class locale-independent float append.",
    ("java/lang/StringBuilder", "append", "(I)Ljava/lang/StringBuilder;"): "Final class decimal int append.",
    ("java/lang/StringBuilder", "append", "(J)Ljava/lang/StringBuilder;"): "Final class decimal long append.",
    ("java/lang/StringBuilder", "append", "(Z)Ljava/lang/StringBuilder;"): "Final class boolean append.",
    ("java/lang/StringBuilder", "append", "(Ljava/lang/String;)Ljava/lang/StringBuilder;"): "Final class final String append.",
    ("java/lang/StringBuilder", "charAt", "(I)C"): "Final class buffer char read.",
    ("java/lang/StringBuilder", "length", "()I"): "Final class buffer length read.",
    ("java/lang/StringBuilder", "setLength", "(I)V"): "Final class buffer length resize.",
    ("java/lang/StringBuilder", "toString", "()Ljava/lang/String;"): "Final class fresh String copy of buffer.",
    ("java/lang/StringBuffer", "<init>", "()V"): "Final class empty buffer allocation.",
    ("java/lang/StringBuffer", "append", "(C)Ljava/lang/StringBuffer;"): "Final class primitive char append.",
    ("java/lang/StringBuffer", "append", "(Ljava/lang/String;)Ljava/lang/StringBuffer;"): "Final class final String append.",
    ("java/lang/StringBuffer", "setLength", "(I)V"): "Final class buffer length resize.",
    ("java/lang/StringBuffer", "toString", "()Ljava/lang/String;"): "Final class fresh String copy of buffer.",

    # Standard JDK exception constructors (no-arg and String message only)
    ("java/lang/AssertionError", "<init>", "()V"): "Standard JDK Error constructor; calls no mod code.",
    ("java/lang/IllegalArgumentException", "<init>", "()V"): "Standard JDK exception constructor; calls no mod code.",
    ("java/lang/IllegalArgumentException", "<init>", "(Ljava/lang/String;)V"): "Standard JDK exception constructor taking final String.",
    ("java/lang/IllegalStateException", "<init>", "()V"): "Standard JDK exception constructor; calls no mod code.",
    ("java/lang/IllegalStateException", "<init>", "(Ljava/lang/String;)V"): "Standard JDK exception constructor taking final String.",
    ("java/lang/IndexOutOfBoundsException", "<init>", "()V"): "Standard JDK exception constructor; calls no mod code.",
    ("java/lang/IndexOutOfBoundsException", "<init>", "(Ljava/lang/String;)V"): "Standard JDK exception constructor taking final String.",
    ("java/lang/MatchException", "<init>", "(Ljava/lang/String;Ljava/lang/Throwable;)V"): "Standard JDK switch-exhaustiveness exception constructor; calls no mod code.",
    ("java/lang/NullPointerException", "<init>", "()V"): "Standard JDK exception constructor; calls no mod code.",
    ("java/lang/NullPointerException", "<init>", "(Ljava/lang/String;)V"): "Standard JDK exception constructor taking final String.",
    ("java/lang/RuntimeException", "<init>", "()V"): "Standard JDK exception constructor; calls no mod code.",
    ("java/lang/RuntimeException", "<init>", "(Ljava/lang/String;)V"): "Standard JDK exception constructor taking final String.",
    ("java/lang/UnsupportedOperationException", "<init>", "()V"): "Standard JDK exception constructor; calls no mod code.",
    ("java/lang/UnsupportedOperationException", "<init>", "(Ljava/lang/String;)V"): "Standard JDK exception constructor taking final String.",
    ("java/util/NoSuchElementException", "<init>", "()V"): "Standard JDK exception constructor; calls no mod code.",
    ("java/util/NoSuchElementException", "<init>", "(Ljava/lang/String;)V"): "Standard JDK exception constructor taking final String.",

    # Array copy, Class metadata (NO desiredAssertionStatus!), Objects null checks, Optional* value containers
    ("java/lang/System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V"): "VM intrinsic array copy; checks runtime array types without calling element methods.",
    ("java/lang/Class", "cast", "(Ljava/lang/Object;)Ljava/lang/Object;"): "Final class runtime type check; calls no method on argument.",
    ("java/lang/Class", "getName", "()Ljava/lang/String;"): "Final class returning immutable binary class name.",
    ("java/lang/Class", "getSimpleName", "()Ljava/lang/String;"): "Final class returning immutable simple class name.",
    ("java/lang/Class", "isInstance", "(Ljava/lang/Object;)Z"): "Final class runtime instanceof check; calls no method on argument.",
    ("java/util/Objects", "isNull", "(Ljava/lang/Object;)Z"): "Pure (obj == null) check; calls no method on argument.",
    ("java/util/Objects", "nonNull", "(Ljava/lang/Object;)Z"): "Pure (obj != null) check; calls no method on argument.",
    ("java/util/Objects", "requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;"): "Pure null check returning argument; calls no method on argument.",
    ("java/util/Objects", "requireNonNull", "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;"): "Pure null check with final String message; calls no method on argument.",

    ("java/util/Optional", "empty", "()Ljava/util/Optional;"): "Final class returning immutable empty singleton.",
    ("java/util/Optional", "get", "()Ljava/lang/Object;"): "Final class returning held reference or throwing NoSuchElementException.",
    ("java/util/Optional", "isEmpty", "()Z"): "Final class pure (value == null) check.",
    ("java/util/Optional", "isPresent", "()Z"): "Final class pure (value != null) check.",
    ("java/util/Optional", "of", "(Ljava/lang/Object;)Ljava/util/Optional;"): "Final class pure null check and wrapper allocation.",
    ("java/util/Optional", "ofNullable", "(Ljava/lang/Object;)Ljava/util/Optional;"): "Final class pure null check and wrapper/empty return.",
    ("java/util/Optional", "orElse", "(Ljava/lang/Object;)Ljava/lang/Object;"): "Final class pure null ternary returning held or fallback reference.",
    ("java/util/OptionalDouble", "empty", "()Ljava/util/OptionalDouble;"): "Final class returning immutable empty singleton.",
    ("java/util/OptionalDouble", "getAsDouble", "()D"): "Final class returning held double or throwing NoSuchElementException.",
    ("java/util/OptionalDouble", "isEmpty", "()Z"): "Final class pure presence check.",
    ("java/util/OptionalDouble", "isPresent", "()Z"): "Final class pure presence check.",
    ("java/util/OptionalDouble", "of", "(D)Ljava/util/OptionalDouble;"): "Final class pure double wrapper allocation.",
    ("java/util/OptionalDouble", "orElse", "(D)D"): "Final class pure double ternary.",
    ("java/util/OptionalInt", "empty", "()Ljava/util/OptionalInt;"): "Final class returning immutable empty singleton.",
    ("java/util/OptionalInt", "getAsInt", "()I"): "Final class returning held int or throwing NoSuchElementException.",
    ("java/util/OptionalInt", "isEmpty", "()Z"): "Final class pure presence check.",
    ("java/util/OptionalInt", "isPresent", "()Z"): "Final class pure presence check.",
    ("java/util/OptionalInt", "of", "(I)Ljava/util/OptionalInt;"): "Final class pure int wrapper allocation.",
    ("java/util/OptionalInt", "orElse", "(I)I"): "Final class pure int ternary.",
    ("java/util/OptionalLong", "empty", "()Ljava/util/OptionalLong;"): "Final class returning immutable empty singleton.",
    ("java/util/OptionalLong", "getAsLong", "()J"): "Final class returning held long or throwing NoSuchElementException.",
    ("java/util/OptionalLong", "isEmpty", "()Z"): "Final class pure presence check.",
    ("java/util/OptionalLong", "isPresent", "()Z"): "Final class pure presence check.",
    ("java/util/OptionalLong", "of", "(J)Ljava/util/OptionalLong;"): "Final class pure long wrapper allocation.",
    ("java/util/OptionalLong", "orElse", "(J)J"): "Final class pure long ternary.",
}

# Sentinel edge indicating a node cannot be proved whole -> becomes `u` in the output table.
UNKNOWN_EDGE = ("!", "", "", "")

# Pure stack-push opcodes allowed before `super.<init>` when proving unconditional-first
# intrusive-holder constructors (`intrusive_first`). None can dereference a reference, branch,
# call a method, read/write a field, or throw.
PURE_PUSH_OPS = {
    *range(1, 18),   # aconst_null, iconst_*, lconst_*, fconst_*, dconst_*, bipush, sipush
    *range(21, 46),  # iload/lload/fload/dload/aload (+ _0.._3)
    89, 90, 91, 92,  # dup, dup_x1, dup_x2, dup2
}

READS_ONLY = re.compile(
    r"^(get|is|has|contains|size|stream|iterator|values|keySet|entrySet|length|equals|hashCode|"
    r"toString|forEach|peek|first|last|indexOf|test|apply|accept|run|intValue|longValue|"
    r"floatValue|doubleValue|booleanValue|ordinal|name|charAt|compare|matcher|elements|nextElement)"
)
FIXED = re.compile(
    r"^(com/mojang/serialization/(?!\w*Builder)|java/util/(regex/Pattern|UUID|Locale|Optional|function/)"
    r"|java/lang/(String|Integer|Long|Float|Double|Boolean|Class|Enum)$|org/slf4j/Logger$"
    r"|com/google/common/collect/Immutable\w+$)"
)

SIZE = {op: 0 for op in range(256)}
for _op in (16, 18, *range(21, 26), *range(54, 59), 169, 188):
    SIZE[_op] = 1
for _op in (17, 19, 20, 132, *range(153, 169), *range(178, 185), 187, 189, 192, 193, 198, 199):
    SIZE[_op] = 2
SIZE[197] = 3
for _op in (185, 186, 200, 201):
    SIZE[_op] = 4


def game(name: str) -> bool:
    return name.startswith(
        (
            "net/minecraft/",
            "com/mojang/blaze3d/",
            "com/mojang/math/",
            "com/mojang/renderpearl/",
            "com/mojang/realmsclient/",
        )
    )


def params(desc: str) -> list[str]:
    return re.findall(r"\[*(?:L[^;]+;|[A-Z])", desc[1 : desc.index(")")])


def no_callback_external(owner: str, name: str, desc: str) -> bool:
    return (owner, name, desc) in NO_CALLBACK_EXTERNAL


class Class:
    """What the table needs of one class file."""

    def __init__(self, data: bytes):
        self.data = data
        n = struct.unpack_from(">H", data, 8)[0]
        cp: list = [None] * n
        at, i = 10, 1
        while i < n:
            tag = data[at]
            if tag == 1:
                size = struct.unpack_from(">H", data, at + 1)[0]
                cp[i] = data[at + 3 : at + 3 + size].decode("utf-8", "replace")
                at += 3 + size
            elif tag in (3, 4):
                cp[i] = (tag,)
                at += 5
            elif tag in (5, 6):
                cp[i] = (tag,)
                at += 9
                i += 1
            elif tag in (7, 8, 16, 19, 20):
                cp[i] = (tag, struct.unpack_from(">H", data, at + 1)[0])
                at += 3
            elif tag in (9, 10, 11, 12, 17, 18):
                cp[i] = (tag, *struct.unpack_from(">HH", data, at + 1))
                at += 5
            elif tag == 15:
                cp[i] = (tag, data[at + 1], struct.unpack_from(">H", data, at + 2)[0])
                at += 4
            else:
                raise ValueError(f"constant {tag}")
            i += 1
        self.cp = cp
        self.flags, this, sup, count = struct.unpack_from(">HHHH", data, at)
        self.name = self.cls(this)
        self.super = self.cls(sup) if sup else None
        at += 8
        self.interfaces = [
            self.cls(struct.unpack_from(">H", data, at + 2 * k)[0]) for k in range(count)
        ]
        at += 2 * count
        self.fields, at = self.members(at)
        self.methods, at = self.members(at)
        attrs, at = self.attributes(at)
        self.bootstraps = []
        for name, start, _size in attrs:
            if name == "BootstrapMethods":
                k = struct.unpack_from(">H", data, start)[0]
                p = start + 2
                for _ in range(k):
                    ref, argc = struct.unpack_from(">HH", data, p)
                    args = struct.unpack_from(f">{argc}H", data, p + 4)
                    p += 4 + 2 * argc
                    self.bootstraps.append((ref, args))
        self.targets: set[int] | None = None

    def cls(self, i: int) -> str:
        return self.cp[self.cp[i][1]]

    def nat(self, i: int) -> tuple[str, str]:
        _, name, desc = self.cp[i]
        return self.cp[name], self.cp[desc]

    def ref(self, i: int) -> tuple[str, str, str, bool]:
        tag, owner, nat = self.cp[i]
        return (self.cls(owner), *self.nat(nat), tag == 11)

    def attributes(self, at: int):
        count = struct.unpack_from(">H", self.data, at)[0]
        at += 2
        out = []
        for _ in range(count):
            name, size = struct.unpack_from(">HI", self.data, at)
            out.append((self.cp[name], at + 6, size))
            at += 6 + size
        return out, at

    def members(self, at: int):
        count = struct.unpack_from(">H", self.data, at)[0]
        at += 2
        out = {}
        for _ in range(count):
            flags, name, desc = struct.unpack_from(">HHH", self.data, at)
            attrs, at = self.attributes(at + 6)
            out[(self.cp[name], self.cp[desc])] = (flags, attrs)
        return out, at

    def code(self, attrs):
        """`(offset, opcode, operand)` of a method, handler count, or `(None, 0)`."""
        for name, start, _ in attrs:
            if name != "Code":
                continue
            size = struct.unpack_from(">I", self.data, start + 4)[0]
            base = start + 8
            d, at, out = self.data, base, []
            self.targets = set()
            end = base + size
            while at < end:
                op = d[at]
                pc = at - base
                if op == 196:
                    wide = d[at + 1]
                    out.append((pc, wide, struct.unpack_from(">H", d, at + 2)[0]))
                    at += 6 if wide == 132 else 4
                    continue
                if op in (170, 171):
                    self.targets = None
                    p = base + ((pc + 4) & ~3)
                    if op == 170:
                        _, low, high = struct.unpack_from(">iii", d, p)
                        at = p + 12 + 4 * (high - low + 1)
                    else:
                        _, pairs = struct.unpack_from(">ii", d, p)
                        at = p + 8 + 8 * pairs
                    out.append((pc, op, 0))
                    continue
                n = SIZE[op]
                arg = 0
                if n == 1:
                    arg = d[at + 1]
                elif n >= 2:
                    arg = struct.unpack_from(">H", d, at + 1)[0]
                if 153 <= op <= 168 or op in (198, 199, 200, 201):
                    if self.targets is not None:
                        wide = struct.unpack_from(">i", d, at + 1)[0] if op > 199 else 0
                        self.targets.add(pc + (wide or arg - (arg >> 15 << 16)))
                out.append((pc, op, arg))
                at += 1 + n
            handlers = struct.unpack_from(">H", d, end)[0]
            return out, handlers
        return None, 0


class World:
    def __init__(self, jars: list[str]):
        self.classes: dict[str, list[Class]] = {}
        self.client_jar: str | None = None
        self.server_jar: str | None = None
        for jar in jars:
            raw = Path(jar).read_bytes()
            with zipfile.ZipFile(io.BytesIO(raw)) as z:
                names_in_jar = z.namelist()
                bundled = [n for n in names_in_jar if n.startswith("META-INF/versions/") and n.endswith(".jar")]
                if bundled:
                    raw = z.read(bundled[0])
            digest = hashlib.sha256(raw).hexdigest()
            with zipfile.ZipFile(io.BytesIO(raw)) as z:
                names_in_jar = z.namelist()
                is_client = "net/minecraft/client/main/Main.class" in names_in_jar
                if is_client:
                    if self.client_jar is not None:
                        raise ValueError("more than one client jar supplied")
                    self.client_jar = digest
                else:
                    if self.server_jar is not None:
                        raise ValueError("more than one server jar supplied")
                    self.server_jar = digest
                for entry in names_in_jar:
                    if entry.endswith(".class") and game(entry):
                        data = z.read(entry)
                        c = Class(data)
                        have = self.classes.setdefault(c.name, [])
                        if all(h.data != data for h in have):
                            have.append(c)
        if not self.client_jar or not self.server_jar:
            raise ValueError("expected both a client jar and a server game jar")
        self.below = defaultdict(set)
        for name, versions in self.classes.items():
            for c in versions:
                for up in [c.super, *c.interfaces]:
                    if up:
                        self.below[up].add(name)
        self.cones: dict[str, frozenset] = {}
        self.holds: dict[str, bool] = {}
        self.clinit_cache: dict[str, set | None] = {}
        self.edges: dict = {}
        self.unknown: set = set()
        self.has_code: set = set()
        self.writers = defaultdict(set)
        self.changers = defaultdict(set)
        self.lists: dict = {}
        for name in self.classes:
            for c in self.classes[name]:
                for key, (flags, attrs) in c.methods.items():
                    self.scan(c, key, flags, attrs)
        self.intrusive_first = self.compute_intrusive_first()

    def cone(self, name: str) -> frozenset:
        if name not in self.cones:
            out, todo = set(), [name]
            while todo:
                x = todo.pop()
                if x not in out:
                    out.add(x)
                    todo.extend(self.below.get(x, ()))
            self.cones[name] = frozenset(out)
        return self.cones[name]

    def ups(self, name: str) -> list[str]:
        out, todo = [], [name]
        while todo:
            x = todo.pop(0)
            if x in out or x not in self.classes:
                continue
            out.append(x)
            for c in self.classes[x]:
                todo.extend(u for u in [c.super, *c.interfaces] if u)
        return out

    def declares(self, name: str, kind: str, key) -> bool:
        return any(key in getattr(c, kind) for c in self.classes.get(name, ()))

    def resolve(self, owner: str, kind: str, key):
        return next((u for u in self.ups(owner) if self.declares(u, kind, key)), None)

    def is_interface(self, name: str) -> bool:
        return any((c.flags & 0x200) != 0 for c in self.classes.get(name, ()))

    def is_final_class(self, name: str) -> bool:
        versions = self.classes.get(name)
        return bool(versions) and all(
            (c.flags & 0x10) != 0 and (c.flags & 0x200) == 0 for c in versions
        )

    def is_final_method(self, owner: str, name: str, desc: str) -> bool:
        if self.is_interface(owner):
            return False
        where = self.resolve(owner, "methods", (name, desc))
        if not where or self.is_interface(where):
            return False
        versions = self.classes.get(where)
        return bool(versions) and all(
            (name, desc) in c.methods
            and (c.methods[(name, desc)][0] & 0x10) != 0
            and (c.methods[(name, desc)][0] & 0x0408) == 0
            for c in versions
        )

    def interface_has_default_method(self, name: str) -> bool:
        return any(
            (flags & 0x0408) == 0 and key[0] != "<clinit>"
            for c in self.classes.get(name, ())
            for key, (flags, _) in c.methods.items()
        )

    def clinit_edges(self, owner: str) -> set | None:
        """JLS 12.4.1 initialization chain for `owner`, or `None` if an external class/interface may run."""
        if owner in self.clinit_cache:
            return self.clinit_cache[owner]
        if owner not in self.classes:
            self.clinit_cache[owner] = None
            return None
        if self.is_interface(owner):
            res = {("m", owner, "<clinit>", "()V")}
            self.clinit_cache[owner] = res
            return res
        out = set()
        seen_classes = set()
        todo_classes = [owner]
        seen_ifaces = set()
        todo_ifaces = []
        while todo_classes:
            cur = todo_classes.pop()
            if cur in seen_classes:
                continue
            if not game(cur):
                if cur in PURE_JDK_SUPERS:
                    continue
                self.clinit_cache[owner] = None
                return None
            if cur not in self.classes:
                self.clinit_cache[owner] = None
                return None
            seen_classes.add(cur)
            out.add(("m", cur, "<clinit>", "()V"))
            for c in self.classes[cur]:
                if c.super:
                    todo_classes.append(c.super)
                todo_ifaces.extend(c.interfaces)
        while todo_ifaces:
            iface = todo_ifaces.pop()
            if iface in seen_ifaces:
                continue
            seen_ifaces.add(iface)
            if not game(iface):
                if iface in PURE_JDK_INTERFACES:
                    continue
                self.clinit_cache[owner] = None
                return None
            if iface not in self.classes:
                self.clinit_cache[owner] = None
                return None
            if self.interface_has_default_method(iface):
                out.add(("m", iface, "<clinit>", "()V"))
            for c in self.classes[iface]:
                todo_ifaces.extend(c.interfaces)
        self.clinit_cache[owner] = out
        return out

    def compute_intrusive_first(self) -> dict[tuple[str, str], str]:
        """Map `(owner, desc)` of every `<init>` proven to reach `BuiltInRegistries.<FIELD>.createIntrusiveHolder(this)`
        unconditionally before any argument dereference or non-Object super call, to `<FIELD>`."""
        def direct_field(c: Class, attrs) -> str | None:
            code, handlers = c.code(attrs)
            if not code or handlers > 0 or len(code) < 6:
                return None
            ops = [(op, arg) for _, op, arg in code[:6]]
            if ops[0][0] != 42:
                return None
            if ops[1][0] != 183 or c.ref(ops[1][1])[:3] != ("java/lang/Object", "<init>", "()V"):
                return None
            if ops[2][0] != 42:
                return None
            if ops[3][0] != 178:
                return None
            fref = c.ref(ops[3][1])
            if fref[0] != "net/minecraft/core/registries/BuiltInRegistries":
                return None
            if ops[4][0] != 42 or ops[5][0] != 185:
                return None
            mref = c.ref(ops[5][1])
            if mref[0] in ("net/minecraft/core/Registry", "net/minecraft/core/DefaultedRegistry") and mref[1] == "createIntrusiveHolder":
                return fref[1]
            return None

        def super_init_if_pure_prefix(c: Class, attrs) -> tuple[str, str] | None:
            code, handlers = c.code(attrs)
            if not code or handlers > 0:
                return None
            for _, op, arg in code:
                if op in (18, 19, 20):
                    if c.cp[arg][0] in (15, 17):
                        return None
                    continue
                if op in PURE_PUSH_OPS:
                    continue
                if op == 183:
                    ref = c.ref(arg)
                    if ref[1] == "<init>" and ref[0] in (c.super, c.name):
                        return (ref[0], ref[2])
                    return None
                return None
            return None

        found: dict[tuple[str, str], str] = {}
        for name, versions in self.classes.items():
            init_descs = {k[1] for c in versions for k in c.methods if k[0] == "<init>"}
            for mdesc in init_descs:
                fields = set()
                ok = True
                for c in versions:
                    if ("<init>", mdesc) not in c.methods:
                        ok = False
                        break
                    f = direct_field(c, c.methods[("<init>", mdesc)][1])
                    if f is None:
                        ok = False
                        break
                    fields.add(f)
                if ok and len(fields) == 1:
                    found[(name, mdesc)] = next(iter(fields))

        changed = True
        while changed:
            changed = False
            for name, versions in self.classes.items():
                init_descs = {k[1] for c in versions for k in c.methods if k[0] == "<init>"}
                for mdesc in init_descs:
                    if (name, mdesc) in found:
                        continue
                    fields = set()
                    ok = True
                    for c in versions:
                        if ("<init>", mdesc) not in c.methods:
                            ok = False
                            break
                        sup = super_init_if_pure_prefix(c, c.methods[("<init>", mdesc)][1])
                        if sup not in found:
                            ok = False
                            break
                        fields.add(found[sup])
                    if ok and len(fields) == 1:
                        found[(name, mdesc)] = next(iter(fields))
                        changed = True
        return found

    def is_concrete_non_generic_game(self, name: str) -> bool:
        if not self.is_final_class(name):
            return False
        if name not in self.holds:
            self.holds[name] = any(
                flags & 8 == 0
                and any(
                    attr == "Signature"
                    and re.search(
                        r"(^|[;<*+\-\[])T[^;<]+;",
                        v.cp[struct.unpack_from(">H", v.data, start)[0]],
                    )
                    for attr, start, _ in attrs
                )
                for t in {u for low in self.cone(name) for u in self.ups(low)}
                for v in self.classes.get(t, ())
                for flags, attrs in v.fields.values()
            )
        return not self.holds[name]

    def operand(self, c: Class, code, at: int) -> str | None:
        if not at or c.targets is None or code[at][0] in c.targets:
            return None
        _pc, op, arg = code[at - 1]
        if op in (178, 180):
            desc = c.ref(arg)[2]
        elif op in (182, 183, 184, 185):
            desc = c.ref(arg)[2].rpartition(")")[2]
        elif op == 192:
            desc = f"L{c.cls(arg)};"
        else:
            return None
        if desc == "Ljava/lang/String;":
            return ""
        if desc[0] != "L":
            return None
        name = desc[1:-1]
        return name if self.is_concrete_non_generic_game(name) else None

    def handle(self, c: Class, a: int) -> tuple[set, bool]:
        k = c.cp[a]
        if k[0] == 17:
            # ConstantDynamic bootstrap can run arbitrary code.
            return set(), True
        if k[0] != 15:
            return set(), False
        ref = c.ref(k[2])
        if k[1] in (1, 2, 3, 4):
            if not game(ref[0]):
                if k[1] == 2 and (ref[0], ref[1], ref[2]) in FINAL_JDK_STATIC_FIELDS:
                    return set(), False
                return set(), True
            where = self.resolve(ref[0], "fields", ref[1:3]) or ref[0]
            out = {("s" if k[1] in (2, 4) else "f", where, *ref[1:3])}
            if k[1] in (2, 4):
                cl = self.clinit_edges(where)
                if cl is None:
                    return set(), True
                out |= cl
            return out, False
        if not game(ref[0]):
            if no_callback_external(ref[0], ref[1], ref[2]):
                return set(), False
            return set(), True
        where = self.resolve(ref[0], "methods", (ref[1], ref[2]))
        if k[1] in (6, 7, 8):
            target = where or ref[0]
            out = {("m", target, ref[1], ref[2])}
            if k[1] in (6, 8):
                cl = self.clinit_edges(target)
                if cl is None:
                    return set(), True
                out |= cl
            return out, False
        return {("v", ref[0], ref[1], ref[2])}, False

    def check_external(self, c: Class, code, at: int, ref) -> tuple[set, bool]:
        owner, name, desc, _ = ref
        if owner.startswith("["):
            if (name, desc) == ("clone", "()Ljava/lang/Object;"):
                return set(), False
            return set(), True
        if no_callback_external(owner, name, desc):
            return set(), False
        if (owner, name, desc) in {
            ("java/lang/String", "valueOf", "(Ljava/lang/Object;)Ljava/lang/String;"),
            ("java/lang/StringBuilder", "append", "(Ljava/lang/Object;)Ljava/lang/StringBuilder;"),
            ("java/lang/StringBuffer", "append", "(Ljava/lang/Object;)Ljava/lang/StringBuffer;"),
        }:
            told = self.operand(c, code, at)
            if told == "":
                return set(), False
            if told:
                return {("v", told, "toString", "()Ljava/lang/String;")}, False
        return set(), True

    def check_indy(self, c: Class, arg: int) -> tuple[set, bool]:
        boot, nat = c.cp[arg][1:]
        factory, args = c.bootstraps[boot]
        by_owner, by_name, _, _ = c.ref(c.cp[factory][2])
        nat_name, nat_desc = c.nat(nat)
        if by_owner == "java/lang/invoke/LambdaMetafactory":
            made = set()
            for a in args:
                e, unk = self.handle(c, a)
                if unk:
                    return set(), True
                made |= e
            return made, False
        if by_owner == "java/lang/invoke/StringConcatFactory":
            for a in args:
                if c.cp[a][0] in (15, 17):
                    return set(), True
            made = set()
            for t in params(nat_desc):
                if t in PRIMS or t == "Ljava/lang/String;":
                    continue
                if t[0] == "L" and self.is_concrete_non_generic_game(t[1:-1]):
                    made.add(("v", t[1:-1], "toString", "()Ljava/lang/String;"))
                else:
                    return set(), True
            return made, False
        if by_owner == "java/lang/runtime/ObjectMethods":
            made = set()
            for a in args:
                e, unk = self.handle(c, a)
                if unk:
                    return set(), True
                made |= e
            for e in list(made):
                if e[0] in ("f", "s"):
                    t = e[3]
                    if t in PRIMS or t == "Ljava/lang/String;":
                        continue
                    if t[0] == "L" and self.is_concrete_non_generic_game(t[1:-1]):
                        if nat_name == "equals":
                            made.add(("v", t[1:-1], "equals", "(Ljava/lang/Object;)Z"))
                        elif nat_name == "hashCode":
                            made.add(("v", t[1:-1], "hashCode", "()I"))
                        elif nat_name == "toString":
                            made.add(("v", t[1:-1], "toString", "()Ljava/lang/String;"))
                        else:
                            return set(), True
                    else:
                        return set(), True
            return made, False
        if by_owner == "java/lang/runtime/SwitchBootstraps" and by_name == "typeSwitch":
            # Only pure Class (7), String (8), Integer (3) labels are side-effect free;
            # ConstantDynamic (17, e.g. EnumDesc) or enumSwitch initializes/calls enum methods.
            for a in args:
                if c.cp[a][0] not in (3, 7, 8):
                    return set(), True
            return set(), False
        return set(), True

    def scan(self, c: Class, key, flags: int, attrs):
        me = ("m", c.name, *key)
        if flags & 0x100:  # ACC_NATIVE
            self.unknown.add(me)
            return
        code, _handlers = c.code(attrs)
        edges = self.edges.setdefault(me, set())
        if code is None:
            return
        self.has_code.add(me)
        # B3(a): every static method (other than <clinit> itself) and every constructor triggers
        # JLS 12.4 class initialization of its declaring class, superclass chain, and default superinterfaces.
        if (flags & 0x0008 and key[0] != "<clinit>") or key[0] == "<init>":
            clinit = self.clinit_edges(c.name)
            if clinit is None:
                self.unknown.add(me)
            else:
                edges |= clinit
        read_fields = set()
        stores = False
        changes = set()
        for at, (_pc, op, arg) in enumerate(code):
            if op in (178, 179, 180, 181):
                owner, name, desc, _ = c.ref(arg)
                if not game(owner):
                    if op == 178 and (owner, name, desc) in FINAL_JDK_STATIC_FIELDS:
                        continue
                    self.unknown.add(me)
                    continue
                where = self.resolve(owner, "fields", (name, desc)) or owner
                node = ("s" if op in (178, 179) else "f", where, name, desc)
                if op in (178, 180):
                    edges.add(node)
                    read_fields.add(node)
                else:
                    self.writers[node].add(me)
                    if op == 179:
                        cl = self.clinit_edges(where)
                        if cl is None:
                            self.unknown.add(me)
                        else:
                            edges |= cl
            elif op == 187:
                cls = c.cls(arg)
                if game(cls):
                    cl = self.clinit_edges(cls)
                    if cl is None:
                        self.unknown.add(me)
                    else:
                        edges |= cl
                elif not any(o == cls and n == "<init>" for (o, n, _) in NO_CALLBACK_EXTERNAL):
                    self.unknown.add(me)
            elif op in (182, 183, 184, 185):
                ref = c.ref(arg)
                if not game(ref[0]):
                    ext_edges, unk = self.check_external(c, code, at, ref)
                    if unk:
                        self.unknown.add(me)
                    else:
                        edges |= ext_edges
                    if not READS_ONLY.match(ref[1]) and ref[1] != "<init>" and not FIXED.match(ref[0]):
                        changes.add(f"L{ref[0]};")
                else:
                    where = self.resolve(ref[0], "methods", (ref[1], ref[2]))
                    if op in (183, 184):
                        edges.add(("m", where or ref[0], ref[1], ref[2]))
                    else:
                        edges.add(("v", ref[0], ref[1], ref[2]))
            elif op == 186:
                made, unk = self.check_indy(c, arg)
                if unk:
                    self.unknown.add(me)
                else:
                    edges |= made
            elif 79 <= op <= 86:
                stores = True
            elif op in (18, 19, 20):
                k = c.cp[arg]
                if k[0] in (15, 17):
                    self.unknown.add(me)
        for node in read_fields:
            if node[3] in changes or (stores and node[3][0] == "["):
                self.changers[node].add(me)

    def constant(self, node) -> bool:
        return any(
            node[2:] in c.fields and any(a[0] == "ConstantValue" for a in c.fields[node[2:]][1])
            for c in self.classes.get(node[1], ())
        )

    def field_type_mutable_external(self, desc: str) -> bool:
        if desc in PRIMS or desc.startswith("["):
            return False
        if desc.startswith("L") and desc.endswith(";"):
            ty = desc[1:-1]
            if game(ty) or ty in IMMUTABLE_JDK_TYPES:
                return False
            return True
        return True

    def next(self, node) -> set:
        kind = node[0]
        if kind == "m":
            if node[2] != "<clinit>" and node not in self.has_code:
                return {UNKNOWN_EDGE}
            return set(self.edges.get(node, ()))
        if kind == "v":
            _, owner, name, desc = node
            # B3(d): virtual dispatch is proven only if the target class is final or the
            # resolved concrete method is final (no mod subclass can override it).
            if not self.is_final_class(owner) and not self.is_final_method(owner, name, desc):
                return {UNKNOWN_EDGE}
            out = set()
            where = self.resolve(owner, "methods", (name, desc))
            if where:
                out.add(("m", where, name, desc))
            for low in self.cone(owner):
                if low != where and self.declares(low, "methods", (name, desc)):
                    out.add(("m", low, name, desc))
            if (name, desc) not in IDENTITY and not any(m in self.has_code for m in out):
                return {UNKNOWN_EDGE}
            return out
        if kind == "a":
            made = ("m", *node[1:])
            out = set()
            for low in self.cone(node[1]):
                for c in self.classes.get(low, ()):
                    for k in c.methods:
                        if k[0] == "<init>" and made in self.edges.get(("m", low, *k), ()):
                            if ("a", low, *k) != node:
                                out.add(("a", low, *k))
                                out.add(("m", low, *k))
            return out
        if kind == "f":
            if self.field_type_mutable_external(node[3]):
                return {UNKNOWN_EDGE}
            return self.stored(node)
        if kind == "s":
            if self.field_type_mutable_external(node[3]):
                return {UNKNOWN_EDGE}
            clinit = self.clinit_edges(node[1])
            if clinit is None:
                return {UNKNOWN_EDGE}
            return self.stored(node) | clinit
        return set()

    def stored(self, node) -> set:
        out = set()
        for w in self.writers[node] | self.changers[node]:
            out.add(w)
            if w[2] == "<init>":
                out.add(("a", *w[1:]))
        return out

    def letter(self, node) -> str:
        if node[0] not in "fs":
            return node[0]
        flags = [c.fields[node[2:]][0] for c in self.classes.get(node[1], ()) if node[2:] in c.fields]
        final = flags and all(f & 0x10 for f in flags)
        return node[0] if final else {"f": "g", "s": "t"}[node[0]]

    def closure(self, root, cap: int):
        seen, todo = {root}, [root]
        while todo:
            x = todo.pop()
            if x == UNKNOWN_EDGE or x in self.unknown:
                return None
            if x[0] == "a" and ("m", *x[1:]) in self.unknown:
                return None
            for y in self.edge_list(x):
                if y == UNKNOWN_EDGE or y in self.unknown:
                    return None
                if y not in seen:
                    seen.add(y)
                    todo.append(y)
                    if len(seen) > cap:
                        return None
        return seen

    def edge_list(self, node) -> tuple:
        if node not in self.lists:
            self.lists[node] = tuple(sorted(self.next(node)))
        return self.lists[node]


def rows(w: World, sources: list[Path], version: str) -> str:
    text = "".join(
        f.read_text(errors="replace") for d in sources for f in sorted(d.rglob("*.rs"))
    )
    owners = set(re.findall(r"(?:net/minecraft|com/mojang)/[\w/$]+", text)) & set(w.classes)
    for name in list(owners):
        owners.update(w.ups(name))
    names = set(re.findall(r'"([\w$<>]+)"', text))
    keep: set = set()
    unread: set = set()
    for owner in sorted(owners):
        for c in w.classes[owner]:
            for key, (flags, _) in c.methods.items():
                if key[0] not in names or key[0] == "<clinit>":
                    continue
                slot = not flags & 0xA and key[0] != "<init>"
                found = w.closure(("v" if slot else "m", owner, *key), CAP)
                if found is None:
                    unread.add(("u", owner, *key))
                else:
                    keep |= found
            for key in c.fields:
                static = bool(c.fields[key][0] & 8)
                if static or key[0] in names:
                    found = w.closure(("s" if static else "f", owner, *key), CAP)
                    if found is None:
                        unread.add(("u", owner, *key))
                    else:
                        keep |= found
        for key in IDENTITY:
            if w.resolve(owner, "methods", key) is None:
                found = w.closure(("v", owner, *key), CAP)
                if found is None:
                    unread.add(("u", owner, *key))
                else:
                    keep |= found
    keep |= unread
    intrusive_entries = sorted(w.intrusive_first.items())
    classes = {n[1] for n in keep} | {c for (c, _), _ in intrusive_entries}
    for n in list(keep):
        if n[0] == "v":
            classes |= w.cone(n[1])
    for name in list(classes) + sorted(owners):
        classes.update(w.ups(name))
    order = sorted(classes)
    at = {c: i for i, c in enumerate(order)}
    external_list = sorted(NO_CALLBACK_EXTERNAL)
    out = [
        f"# Written by tools/generate_game_member_runs.py from {version}'s jars. Names, digests and edges only.",
        f"version {version}",
        f"client_jar {w.client_jar}",
        f"server_jar {w.server_jar}",
        f"external {len(external_list)}",
    ]
    for owner, name, desc in external_list:
        out.append(f"{owner}#{name}{desc}")
    out.append(f"classes {len(order)}")
    last = ""
    for name in order:
        same = 0
        while same < min(len(name), len(last)) and name[same] == last[same]:
            same += 1
        ups = sorted(
            {at[u] for c in w.classes.get(name, ()) for u in [c.super, *c.interfaces] if u in at}
        )
        out.append(
            f"{same} {name[same:]} {','.join(map(str, ups)) if name in w.classes else 'x'}"
            f"{'i' if any(c.flags & 0x200 for c in w.classes.get(name, ())) else ''}"
            f"{'*' if name in owners else ''}"
        )
        last = name
    words = sorted(
        {n[2] for n in keep}
        | {n[3] for n in keep}
        | {desc for (_, desc), _ in intrusive_entries}
        | {field for _, field in intrusive_entries}
    )
    word = {t: i for i, t in enumerate(words)}
    out.append(f"words {len(words)}")
    out += words
    out.append(f"intrusive_first {len(intrusive_entries)}")
    for (cls, desc), reg_field in intrusive_entries:
        out.append(f"{at[cls]} {word[desc]} {word[reg_field]}")
    nodes = sorted(keep)
    index = {n: i for i, n in enumerate(nodes)}
    out.append(f"nodes {len(nodes)}")
    for n in nodes:
        edges = " ".join(str(index[e]) for e in w.edge_list(n)) if n[0] != "u" else ""
        out.append(f"{w.letter(n)}{at[n[1]]} {word[n[2]]} {word[n[3]]} {edges}".rstrip())
    from collections import Counter
    counts = Counter(w.letter(n) for n in nodes)
    print(
        f"{len(nodes)} nodes, {len(order)} classes, {len(unread)} members left out, "
        f"intrusive_first={len(intrusive_entries)}, external={len(external_list)}, "
        f"by_kind={dict(sorted(counts.items()))}",
        file=sys.stderr,
    )
    return "\n".join(out) + "\n"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--jar", action="append", required=True)
    p.add_argument("--sources", action="append", required=True, type=Path)
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--version", default="26.3")
    p.add_argument("--check", action="store_true")
    a = p.parse_args()
    table = rows(World(a.jar), a.sources, a.version)
    if a.check:
        if a.output.read_text() != table:
            sys.exit(f"{a.output} is not what these jars and sources give")
    else:
        a.output.write_text(table)


if __name__ == "__main__":
    main()
