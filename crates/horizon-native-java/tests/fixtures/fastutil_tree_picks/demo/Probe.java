package demo;

import it.unimi.dsi.fastutil.bytes.Byte2IntRBTreeMap;
import it.unimi.dsi.fastutil.bytes.ByteRBTreeSet;
import it.unimi.dsi.fastutil.chars.Char2IntAVLTreeMap;
import it.unimi.dsi.fastutil.chars.CharRBTreeSet;
import it.unimi.dsi.fastutil.doubles.Double2IntAVLTreeMap;
import it.unimi.dsi.fastutil.doubles.DoubleRBTreeSet;
import it.unimi.dsi.fastutil.floats.Float2IntRBTreeMap;
import it.unimi.dsi.fastutil.floats.FloatAVLTreeSet;
import it.unimi.dsi.fastutil.ints.Int2IntRBTreeMap;
import it.unimi.dsi.fastutil.ints.Int2ObjectRBTreeMap;
import it.unimi.dsi.fastutil.ints.IntAVLTreeSet;
import it.unimi.dsi.fastutil.ints.IntRBTreeSet;
import it.unimi.dsi.fastutil.longs.Long2IntAVLTreeMap;
import it.unimi.dsi.fastutil.longs.LongRBTreeSet;
import it.unimi.dsi.fastutil.objects.Object2BooleanAVLTreeMap;
import it.unimi.dsi.fastutil.objects.Object2IntRBTreeMap;
import it.unimi.dsi.fastutil.objects.Object2ObjectAVLTreeMap;
import it.unimi.dsi.fastutil.objects.Object2ReferenceRBTreeMap;
import it.unimi.dsi.fastutil.objects.ObjectAVLTreeSet;
import it.unimi.dsi.fastutil.objects.ObjectRBTreeSet;
import it.unimi.dsi.fastutil.shorts.Short2IntRBTreeMap;
import it.unimi.dsi.fastutil.shorts.ShortAVLTreeSet;
import java.math.BigDecimal;
import java.util.*;
import java.util.function.Function;
import java.util.function.IntSupplier;
import java.util.function.Supplier;
import java.util.stream.Stream;

/**
 * Picks of the first and last key of a fastutil RB/AVL tree. {@code java25.txt}
 * is what JDK 25 prints for them with fastutil 8.5.18.
 */
public class Probe {
    static double zero = 0.0;
    static float zeroF = 0.0f;

    static <S extends Collection<String>> S abc(S set) {
        set.add("c");
        set.add("a");
        set.add("b");
        return set;
    }

    static ObjectRBTreeSet<String> set() {
        return abc(new ObjectRBTreeSet<String>());
    }

    static IntRBTreeSet ints() {
        IntRBTreeSet set = new IntRBTreeSet();
        set.add(5);
        set.add(1);
        set.add(3);
        set.add(7);
        return set;
    }

    static Object2IntRBTreeMap<String> map() {
        Object2IntRBTreeMap<String> map = new Object2IntRBTreeMap<String>();
        map.put("c", 3);
        map.put("a", 1);
        map.put("b", 2);
        return map;
    }

    static Int2ObjectRBTreeMap<String> intMap() {
        Int2ObjectRBTreeMap<String> map = new Int2ObjectRBTreeMap<String>();
        map.put(5, "e");
        map.put(-1, "m");
        map.put(3, null);
        return map;
    }

    static String ends(SortedSet<?> set) {
        return set.first() + " " + set.last();
    }

    // Exact rows.

    public static String strings() {
        ObjectRBTreeSet<String> set = new ObjectRBTreeSet<String>();
        for (String key : new String[] {"b", "B", "a", "aa", "10", "9", "\ud83d\ude00"}) {
            set.add(key);
        }
        return set.first() + " " + set.last() + " " + set.getFirst() + " " + set.getLast();
    }

    public static String emptyString() {
        ObjectRBTreeSet<String> set = set();
        set.add("");
        return "[" + set.first() + "]";
    }

    public static String utf16Order() {
        ObjectAVLTreeSet<String> set = new ObjectAVLTreeSet<String>();
        set.add("\ue000");
        set.add("\ud83d\ude00");
        return set.first() + " " + set.last();
    }

    public static String intPicks() {
        IntRBTreeSet set = ints();
        set.add(Integer.MIN_VALUE);
        set.add(Integer.MAX_VALUE);
        return set.firstInt() + " " + set.lastInt() + " " + set.first() + " " + set.last() + " "
                + set.getFirst() + " " + set.getLast();
    }

    public static String intArithmetic() {
        IntAVLTreeSet set = new IntAVLTreeSet();
        set.add(1000);
        set.add(400);
        return (set.firstInt() + 1) + " " + (set.last() + 1);
    }

    public static String singleElement() {
        IntRBTreeSet set = new IntRBTreeSet();
        set.add(7);
        return set.firstInt() + " " + set.lastInt() + " " + set.getFirst() + " " + set.first();
    }

    public static String doubles() {
        DoubleRBTreeSet set = new DoubleRBTreeSet();
        set.add(Double.NaN);
        set.add(1.0);
        set.add(0.0);
        set.add(-0.0);
        set.add(-1.0);
        set.add(Double.POSITIVE_INFINITY);
        set.add(Double.NEGATIVE_INFINITY);
        set.add(Double.NaN);
        return set.firstDouble() + " " + set.lastDouble() + " " + ends(set);
    }

    public static String computedNan() {
        DoubleRBTreeSet set = new DoubleRBTreeSet();
        set.add(zero / zero);
        set.add(-1.0);
        set.add(1.0);
        return set.firstDouble() + " " + set.lastDouble();
    }

    public static String removedNan() {
        DoubleRBTreeSet set = new DoubleRBTreeSet();
        set.add(zero / zero);
        set.add(Double.NaN);
        set.add(1.0);
        set.remove(Double.NaN);
        return set.firstDouble() + " " + set.lastDouble();
    }

    public static String signedZeros() {
        DoubleRBTreeSet set = new DoubleRBTreeSet();
        set.add(0.0);
        set.add(-0.0);
        String both = set.firstDouble() + " " + set.lastDouble();
        set.remove(-0.0);
        return both + " " + set.firstDouble();
    }

    public static String floats() {
        FloatAVLTreeSet set = new FloatAVLTreeSet();
        set.add(Float.NaN);
        set.add(1f);
        set.add(0f);
        set.add(-0f);
        set.add(-1f);
        return set.firstFloat() + " " + set.lastFloat() + " " + ends(set);
    }

    public static String floatZeros() {
        FloatAVLTreeSet set = new FloatAVLTreeSet();
        set.add(zeroF / zeroF);
        set.add(0f);
        set.add(-0f);
        return set.firstFloat() + " " + set.lastFloat();
    }

    public static String chars() {
        CharRBTreeSet set = new CharRBTreeSet();
        for (char unit : "zaZ\uffff0".toCharArray()) {
            set.add(unit);
        }
        return set.firstChar() + " " + (int) set.lastChar() + " " + set.first();
    }

    public static String bytes() {
        ByteRBTreeSet set = new ByteRBTreeSet();
        set.add((byte) 127);
        set.add((byte) -128);
        set.add((byte) 0);
        return set.firstByte() + " " + set.lastByte() + " " + ends(set);
    }

    public static String shorts() {
        ShortAVLTreeSet set = new ShortAVLTreeSet();
        set.add((short) 32767);
        set.add((short) -32768);
        return set.firstShort() + " " + set.lastShort() + " " + ends(set);
    }

    public static String longs() {
        LongRBTreeSet set = new LongRBTreeSet();
        set.add(Long.MAX_VALUE);
        set.add(Long.MIN_VALUE);
        set.add(0L);
        return set.firstLong() + " " + set.lastLong() + " " + ends(set);
    }

    public static String boxedKeys() {
        ObjectRBTreeSet<Object> booleans = new ObjectRBTreeSet<Object>();
        booleans.add(true);
        booleans.add(false);
        ObjectRBTreeSet<Object> characters = new ObjectRBTreeSet<Object>();
        characters.add('z');
        characters.add('a');
        ObjectRBTreeSet<Object> bytes = new ObjectRBTreeSet<Object>();
        bytes.add((byte) 3);
        bytes.add((byte) -3);
        ObjectRBTreeSet<Object> integers = new ObjectRBTreeSet<Object>();
        integers.add(200);
        integers.add(-200);
        ObjectRBTreeSet<Object> longs = new ObjectRBTreeSet<Object>();
        longs.add(2L);
        longs.add(-2L);
        ObjectRBTreeSet<Object> floats = new ObjectRBTreeSet<Object>();
        floats.add(2.5f);
        floats.add(-0f);
        ObjectRBTreeSet<Object> doubles = new ObjectRBTreeSet<Object>();
        doubles.add(2.5);
        doubles.add(zero / zero);
        return ends(booleans) + " " + ends(characters) + " " + ends(bytes) + " " + ends(integers)
                + " " + ends(longs) + " " + ends(floats) + " " + ends(doubles);
    }

    public static String nullComparator() {
        ObjectRBTreeSet<String> set = new ObjectRBTreeSet<String>((Comparator<String>) null);
        abc(set);
        Object2IntRBTreeMap<String> map = new Object2IntRBTreeMap<String>((Comparator<String>) null);
        map.put("b", 1);
        map.put("a", 2);
        return set.first() + " " + map.firstKey();
    }

    public static String mapKeys() {
        Object2IntRBTreeMap<String> map = map();
        Object2BooleanAVLTreeMap<String> flags = new Object2BooleanAVLTreeMap<String>();
        flags.put("b", true);
        flags.put("a", false);
        Object2ObjectAVLTreeMap<String, String> texts = new Object2ObjectAVLTreeMap<String, String>();
        texts.put("y", "1");
        texts.put("x", "2");
        return map.firstKey() + " " + map.lastKey() + " " + flags.firstKey() + " " + flags.lastKey()
                + " " + texts.firstKey() + " " + texts.lastKey();
    }

    public static String keySet() {
        Map<String, Integer> map = map();
        SequencedCollection<String> keys = (SequencedCollection<String>) map.keySet();
        return keys.getFirst() + " " + keys.getLast();
    }

    public static String intMapKeys() {
        Int2ObjectRBTreeMap<String> map = intMap();
        return map.firstIntKey() + " " + map.lastIntKey() + " " + map.firstKey() + " " + map.lastKey();
    }

    public static String doubleMapKeys() {
        Double2IntAVLTreeMap map = new Double2IntAVLTreeMap();
        map.put(0.0, 1);
        map.put(-0.0, 2);
        map.put(Double.NaN, 3);
        map.put(zero / zero, 4);
        return map.firstDoubleKey() + " " + map.lastDoubleKey() + " " + map.firstKey();
    }

    public static String liveKeySet() {
        Map<String, Integer> map = map();
        SequencedCollection<String> keys = (SequencedCollection<String>) map.keySet();
        map.put("0", 0);
        map.put("z", 26);
        return keys.getFirst() + " " + keys.getLast();
    }

    public static String afterClear() {
        ObjectRBTreeSet<String> set = set();
        set.clear();
        set.add("x");
        set.add("d");
        Object2IntRBTreeMap<String> map = map();
        map.clear();
        map.put("q", 1);
        return set.first() + set.last() + map.firstKey() + map.lastKey();
    }

    public static String setRemove() {
        ObjectRBTreeSet<String> set = set();
        set.remove("a");
        return set.first() + set.last();
    }

    public static String setAdd() {
        ObjectRBTreeSet<String> set = set();
        set.add("0");
        set.add("z");
        return set.first() + set.last();
    }

    public static String setAddAll() {
        ObjectRBTreeSet<String> set = set();
        set.addAll(List.of("A", "z"));
        return set.first() + set.last();
    }

    public static String setAddAllTree() {
        ObjectRBTreeSet<String> set = set();
        ObjectRBTreeSet<String> more = new ObjectRBTreeSet<String>();
        more.add("z");
        set.addAll(more);
        return set.first() + set.last();
    }

    public static String setRemoveAll() {
        ObjectRBTreeSet<String> set = set();
        set.removeAll(List.of("a"));
        return set.first() + set.last();
    }

    public static String setRetainAll() {
        ObjectRBTreeSet<String> set = set();
        set.retainAll(List.of("b"));
        return set.first() + set.last();
    }

    public static String setRemoveIf() {
        ObjectRBTreeSet<String> set = set();
        set.removeIf(key -> key.equals("c"));
        return set.first() + set.last();
    }

    public static String collectionsAddAll() {
        ObjectRBTreeSet<String> set = set();
        Collections.addAll(set, "f", "0");
        return set.first() + set.last();
    }

    public static String forEachAdd() {
        ObjectRBTreeSet<String> set = set();
        Stream.of("m", "A").forEach(set::add);
        return set.first() + set.last();
    }

    public static String iteratorRemove() {
        ObjectRBTreeSet<String> set = set();
        Iterator<String> walk = set.iterator();
        while (walk.hasNext()) {
            if (!walk.next().equals("b")) {
                walk.remove();
            }
        }
        return set.first() + set.last();
    }

    public static String intRemove() {
        IntRBTreeSet set = ints();
        set.remove(1);
        return set.firstInt() + " " + set.lastInt();
    }

    public static String intRem() {
        IntRBTreeSet set = ints();
        set.rem(7);
        return set.firstInt() + " " + set.lastInt();
    }

    public static String intAddAll() {
        IntRBTreeSet set = ints();
        IntAVLTreeSet more = new IntAVLTreeSet();
        more.add(-4);
        set.addAll(more);
        return set.firstInt() + " " + set.lastInt();
    }

    public static String intRemoveAll() {
        IntRBTreeSet set = ints();
        set.removeAll(List.of(1));
        return set.firstInt() + " " + set.lastInt();
    }

    public static String intRemoveIf() {
        IntRBTreeSet set = ints();
        set.removeIf((int key) -> key < 4);
        return set.firstInt() + " " + set.lastInt();
    }

    public static String mapRemoveInt() {
        Object2IntRBTreeMap<String> map = map();
        map.removeInt("a");
        return map.firstKey() + map.lastKey();
    }

    public static String mapPut() {
        Object2IntRBTreeMap<String> map = map();
        map.put("0", 0);
        map.put("z", 26);
        return map.firstKey() + map.lastKey();
    }

    public static String mapPutIfAbsent() {
        Object2IntRBTreeMap<String> map = map();
        map.putIfAbsent("0", 0);
        return map.firstKey() + map.lastKey();
    }

    public static String mapAddTo() {
        Object2IntRBTreeMap<String> map = map();
        map.addTo("z", 1);
        return map.firstKey() + map.lastKey();
    }

    public static String mapPutAll() {
        Object2IntRBTreeMap<String> map = map();
        map.putAll(Map.of("!", 1, "~", 2));
        return map.firstKey() + map.lastKey();
    }

    public static String computeIfAbsent() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.computeIfAbsent("a", key -> "1");
        return map.firstKey() + map.lastKey();
    }

    public static String mergeNew() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.merge("z", "26", (old, next) -> old + next);
        return map.firstKey() + map.lastKey();
    }

    public static String computeIfPresentNull() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.computeIfPresent("c", (key, value) -> null);
        return map.firstKey() + map.lastKey();
    }

    public static String mergeNull() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.merge("c", "0", (old, next) -> null);
        return map.firstKey() + map.lastKey();
    }

    public static String computeNull() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.compute("c", (key, value) -> null);
        return map.firstKey() + map.lastKey();
    }

    public static String computeNew() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.compute("e", (key, value) -> "5");
        return map.firstKey() + map.lastKey();
    }

    public static String removeKeyValue() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.remove("c", "3");
        return map.firstKey() + map.lastKey();
    }

    public static String objectRemove() {
        Object2ObjectAVLTreeMap<String, String> map = new Object2ObjectAVLTreeMap<String, String>();
        map.put("c", "3");
        map.put("d", "4");
        map.remove("c");
        return map.firstKey() + map.lastKey();
    }

    public static String intMapPut() {
        Int2IntRBTreeMap map = new Int2IntRBTreeMap();
        map.put(5, 50);
        map.put(9, 90);
        map.put(12, 1);
        return map.firstIntKey() + " " + map.lastIntKey();
    }

    public static String intMapComputeIfAbsent() {
        Int2IntRBTreeMap map = new Int2IntRBTreeMap();
        map.put(5, 50);
        map.put(9, 90);
        map.computeIfAbsent(2, key -> 20);
        return map.firstIntKey() + " " + map.lastIntKey();
    }

    public static String intMapMerge() {
        Int2IntRBTreeMap map = new Int2IntRBTreeMap();
        map.put(5, 50);
        map.put(9, 90);
        map.mergeInt(12, 1, Integer::sum);
        return map.firstIntKey() + " " + map.lastIntKey();
    }

    public static String intMapRemove() {
        Int2IntRBTreeMap map = new Int2IntRBTreeMap();
        map.put(5, 50);
        map.put(9, 90);
        map.remove(5);
        return map.firstIntKey() + " " + map.lastIntKey();
    }

    public static String intMapAddTo() {
        Int2IntRBTreeMap map = new Int2IntRBTreeMap();
        map.put(5, 50);
        map.put(9, 90);
        map.addTo(1, 1);
        return map.firstIntKey() + " " + map.lastIntKey();
    }

    public static String keySetRemove() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        view.keySet().remove("a");
        return map.firstKey() + map.lastKey();
    }

    public static String valuesRemove() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        view.values().remove(3);
        return map.firstKey() + map.lastKey();
    }

    public static String keySetRemoveIf() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        view.keySet().removeIf(key -> key.equals("a"));
        return map.firstKey() + map.lastKey();
    }

    public static String valuesRemoveIf() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        view.values().removeIf(value -> value == 3);
        return map.firstKey() + map.lastKey();
    }

    public static String entrySetRemoveIf() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        view.entrySet().removeIf(entry -> entry.getKey().equals("a"));
        return map.firstKey() + map.lastKey();
    }

    public static String keyIteratorRemove() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        Iterator<String> keys = view.keySet().iterator();
        keys.next();
        keys.remove();
        return map.firstKey() + map.lastKey();
    }

    public static String keySetRetainAll() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        view.keySet().retainAll(List.of("b"));
        return map.firstKey() + map.lastKey();
    }

    public static String keySetClear() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        view.keySet().clear();
        view.put("m", 0);
        return map.firstKey() + map.lastKey();
    }

    public static String emptySet() {
        ObjectRBTreeSet<String> set = new ObjectRBTreeSet<String>();
        String out = "";
        try {
            out += set.first();
        } catch (NoSuchElementException e) {
            out += "first:" + e.getMessage();
        }
        try {
            out += set.getLast();
        } catch (NoSuchElementException e) {
            out += " getLast:" + e.getMessage();
        }
        return out;
    }

    public static String emptiedInts() {
        IntRBTreeSet set = new IntRBTreeSet();
        set.add(1);
        set.remove(1);
        String out = "";
        try {
            out += set.firstInt();
        } catch (NoSuchElementException e) {
            out += "firstInt:" + e.getMessage();
        }
        try {
            out += set.lastInt();
        } catch (NoSuchElementException e) {
            out += " lastInt:" + e.getMessage();
        }
        try {
            out += set.getFirst();
        } catch (NoSuchElementException e) {
            out += " getFirst:" + e.getMessage();
        }
        return out;
    }

    public static String emptyMap() {
        String out = "";
        try {
            out += new Object2IntRBTreeMap<String>().firstKey();
        } catch (NoSuchElementException e) {
            out += "firstKey:" + e.getMessage();
        }
        try {
            out += new Int2ObjectRBTreeMap<String>().lastIntKey();
        } catch (NoSuchElementException e) {
            out += " lastIntKey:" + e.getMessage();
        }
        try {
            Map<String, Integer> view = new Object2IntRBTreeMap<String>();
            out += ((SequencedCollection<String>) view.keySet()).getFirst();
        } catch (NoSuchElementException e) {
            out += " keySet:" + e.getMessage();
        }
        return out;
    }

    // Rows that stay counted. Java's answer is recorded for reference.

    public static String boundRefs() {
        Supplier<String> first = set()::first;
        IntSupplier number = ints()::lastInt;
        CharRBTreeSet chars = new CharRBTreeSet();
        chars.add('b');
        chars.add('a');
        Supplier<Character> unit = chars::firstChar;
        Supplier<Integer> boxed = ints()::firstInt;
        return first.get() + " " + number.getAsInt() + " " + unit.get() + " " + boxed.get();
    }

    public static String unboundRefs() {
        Function<SortedSet<String>, String> first = SortedSet::first;
        Function<Object2IntRBTreeMap<String>, String> key = Object2IntRBTreeMap::lastKey;
        return first.apply(set()) + " " + key.apply(map());
    }

    public static String streamedRefs() {
        CharRBTreeSet chars = new CharRBTreeSet();
        chars.add('b');
        chars.add('a');
        return "" + Stream.of(chars).map(CharRBTreeSet::firstChar).findFirst().get()
                + Optional.of(chars).map(CharRBTreeSet::lastChar).get();
    }

    public static String reversedComparator() {
        ObjectRBTreeSet<String> set = new ObjectRBTreeSet<String>(Comparator.<String>reverseOrder());
        return abc(set).first();
    }

    public static String lambdaComparator() {
        ObjectRBTreeSet<String> set =
                new ObjectRBTreeSet<String>((a, b) -> b.compareTo(a));
        return abc(set).first();
    }

    public static String caseInsensitive() {
        Object2IntRBTreeMap<String> map = new Object2IntRBTreeMap<String>(String.CASE_INSENSITIVE_ORDER);
        map.put("b", 1);
        map.put("A", 2);
        return map.firstKey();
    }

    static final class Own extends ObjectRBTreeSet<String> {}

    static final class OwnMap extends Object2IntRBTreeMap<String> {}

    public static String subclassSet() {
        Own set = new Own();
        return abc(set).first();
    }

    public static String subclassMap() {
        OwnMap map = new OwnMap();
        map.put("b", 1);
        map.put("a", 2);
        return map.firstKey();
    }

    public static String sourceSet() {
        return new ObjectRBTreeSet<String>(List.of("b", "a")).first();
    }

    public static String sourceMap() {
        return new Object2IntRBTreeMap<String>(Map.of("b", 1, "a", 2)).firstKey();
    }

    public static String clonedSet() {
        return (String) ((ObjectRBTreeSet<?>) set().clone()).first();
    }

    public static String nullKey() {
        ObjectRBTreeSet<String> set = set();
        try {
            set.add(null);
        } catch (NullPointerException e) {
            return set.first() + " refused";
        }
        return set.first();
    }

    public static String mixedKeys() {
        ObjectRBTreeSet<Object> set = new ObjectRBTreeSet<Object>();
        set.add(1);
        try {
            set.add("a");
        } catch (ClassCastException e) {
            return set.first() + " refused";
        }
        return "" + set.first();
    }

    public static String replacementCharacter() {
        ObjectRBTreeSet<String> set = set();
        set.add("\ufffd");
        return set.last();
    }

    public static String loneSurrogate() {
        ObjectRBTreeSet<String> set = new ObjectRBTreeSet<String>();
        set.add("\ud83d\ude00".substring(0, 1));
        set.add("\ue000");
        return "" + (int) set.first().charAt(0);
    }

    enum Color {
        RED,
        GREEN
    }

    public static String enumKeys() {
        ObjectRBTreeSet<Color> set = new ObjectRBTreeSet<Color>();
        set.add(Color.GREEN);
        set.add(Color.RED);
        return "" + set.first();
    }

    public static String decimalKeys() {
        ObjectRBTreeSet<BigDecimal> set = new ObjectRBTreeSet<BigDecimal>();
        set.add(new BigDecimal("2"));
        set.add(new BigDecimal("1"));
        return "" + set.first();
    }

    record Named(String name) implements Comparable<Named> {
        public int compareTo(Named other) {
            return other.name.compareTo(name);
        }
    }

    public static String jarKeys() {
        ObjectRBTreeSet<Named> set = new ObjectRBTreeSet<Named>();
        set.add(new Named("a"));
        set.add(new Named("b"));
        return set.first().name();
    }

    public static String typedKeySet() {
        return "" + intMap().keySet().firstInt();
    }

    public static String headSet() {
        return "" + ints().headSet(5).lastInt();
    }

    public static String reversed() {
        return "" + set().reversed().first();
    }

    public static String removeFirst() {
        ObjectRBTreeSet<String> set = set();
        String gone = set.removeFirst();
        return gone + set.first();
    }

    public static String firstEntry() {
        return map().firstEntry().getKey();
    }

    public static String entrySetFirst() {
        return "" + ((SortedSet<?>) map().object2IntEntrySet()).first();
    }

    public static String wrapped() {
        return Collections.unmodifiableSortedSet(set()).first();
    }

    public static String referenceValues() {
        Object2ReferenceRBTreeMap<String, String> map = new Object2ReferenceRBTreeMap<String, String>();
        map.put("b", "1");
        map.put("a", "2");
        return map.firstKey();
    }

    public static String walked() {
        String out = "";
        for (String key : set()) {
            out += key;
        }
        return out;
    }

    public static String text() {
        return "" + set();
    }

    public static String copied() {
        return new ArrayList<>(set()).get(0);
    }

    public static String streamed() {
        return set().stream().findFirst().get();
    }

    public static String primitiveMapKeys() {
        Byte2IntRBTreeMap m0 = new Byte2IntRBTreeMap();
        m0.put((byte) 3, 1);
        m0.put((byte) -3, 1);
        Char2IntAVLTreeMap m1 = new Char2IntAVLTreeMap();
        m1.put('z', 1);
        m1.put('a', 1);
        Short2IntRBTreeMap m2 = new Short2IntRBTreeMap();
        m2.put((short) 300, 1);
        m2.put((short) -300, 1);
        Long2IntAVLTreeMap m3 = new Long2IntAVLTreeMap();
        m3.put(2L, 1);
        m3.put(-2L, 1);
        Float2IntRBTreeMap m4 = new Float2IntRBTreeMap();
        m4.put(1.5f, 1);
        m4.put(-1.5f, 1);
        return m0.firstByteKey() + " " + m0.lastByteKey()
                + " " + (int) m1.firstCharKey() + " " + (int) m1.lastCharKey()
                + " " + m2.firstShortKey() + " " + m2.lastShortKey()
                + " " + m3.firstLongKey() + " " + m3.lastLongKey()
                + " " + m4.firstFloatKey() + " " + m4.lastFloatKey();
    }

    /** Keys of the held class, and a value of any class, leave the mark. */
    public static String rightKeys() {
        ObjectRBTreeSet<String> set = set();
        IntRBTreeSet ints = ints();
        CharRBTreeSet chars = new CharRBTreeSet();
        chars.add('b');
        chars.add('a');
        FloatAVLTreeSet floats = new FloatAVLTreeSet();
        floats.add(2.5f);
        floats.add(1.5f);
        Object2IntRBTreeMap<String> map = map();
        String out = set.contains("a") + " " + set.remove("zz") + " " + ints.contains((Object) 5)
                + " " + ints.remove((Object) 9) + " " + chars.contains('a') + " " + floats.remove(2.5f)
                + " " + map.getInt("b") + " " + map.containsKey("q") + " " + map.containsValue(3)
                + " " + ((Map<String, Integer>) map).values().contains(2);
        return out + " " + set.first() + " " + ints.firstInt() + " " + (int) chars.firstChar()
                + " " + floats.firstFloat() + " " + map.firstKey();
    }

    // A key Java rejects: the model runs on, so these picks stay counted.

    public static String removeOtherClass() {
        ObjectRBTreeSet<String> set = set();
        try {
            set.remove(1);
            return set.first();
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String containsOtherClass() {
        ObjectRBTreeSet<String> set = set();
        try {
            set.contains(1);
            return set.last();
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String removeNull() {
        ObjectRBTreeSet<String> set = set();
        try {
            set.remove(null);
            return set.first();
        } catch (NullPointerException e) {
            return "NPE";
        }
    }

    public static String intContainsOtherClass() {
        IntRBTreeSet set = ints();
        try {
            set.contains((Object) "a");
            return "" + set.firstInt();
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String intRemoveNull() {
        IntRBTreeSet set = ints();
        try {
            set.remove((Object) null);
            return "" + set.firstInt();
        } catch (NullPointerException e) {
            return "NPE";
        }
    }

    public static String mapGetOtherClass() {
        Object2IntRBTreeMap<String> map = map();
        try {
            map.getInt(1);
            return map.firstKey();
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String keySetContainsOtherClass() {
        Object2IntRBTreeMap<String> map = map();
        Map<String, Integer> view = map;
        try {
            view.keySet().contains(1);
            return map.firstKey();
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String wrappedContains() {
        ObjectRBTreeSet<String> set = set();
        try {
            Collections.unmodifiableSet(set).contains(1);
            return set.first();
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String referenceRemove() {
        ObjectRBTreeSet<String> set = set();
        Function<Object, Boolean> remove = set::remove;
        try {
            remove.apply(1);
            return set.first();
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    // A set nothing was added to has no list: its reads are refused.

    public static String freshText() {
        return new ObjectRBTreeSet<String>().toString() + new IntRBTreeSet().toString();
    }

    public static String freshEquals() {
        ObjectRBTreeSet<String> set = new ObjectRBTreeSet<String>();
        ObjectRBTreeSet<String> other = new ObjectRBTreeSet<String>();
        return "" + set.equals(set) + set.equals(other) + List.of(set).contains(other)
                + (set.hashCode() == other.hashCode());
    }

    public static void main(String[] args) throws Exception {
        for (java.lang.reflect.Method method : Probe.class.getDeclaredMethods()) {
            if (java.lang.reflect.Modifier.isPublic(method.getModifiers())
                    && method.getParameterCount() == 0) {
                System.out.println(method.getName() + "=" + method.invoke(null));
            }
        }
    }
}
