package demo;

import it.unimi.dsi.fastutil.Hash;
import it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap;
import it.unimi.dsi.fastutil.ints.IntArrayList;
import it.unimi.dsi.fastutil.ints.IntLinkedOpenHashSet;
import it.unimi.dsi.fastutil.ints.IntOpenHashSet;
import it.unimi.dsi.fastutil.objects.Object2BooleanOpenHashMap;
import it.unimi.dsi.fastutil.objects.Object2ByteOpenHashMap;
import it.unimi.dsi.fastutil.objects.Object2CharOpenHashMap;
import it.unimi.dsi.fastutil.objects.Object2FloatOpenHashMap;
import it.unimi.dsi.fastutil.objects.Object2IntOpenHashMap;
import it.unimi.dsi.fastutil.objects.Object2ObjectOpenHashMap;
import it.unimi.dsi.fastutil.objects.Object2ShortOpenHashMap;
import it.unimi.dsi.fastutil.objects.ObjectArrayList;
import it.unimi.dsi.fastutil.objects.ObjectArraySet;
import it.unimi.dsi.fastutil.objects.ObjectImmutableList;
import it.unimi.dsi.fastutil.objects.ObjectIterator;
import it.unimi.dsi.fastutil.objects.ObjectIterators;
import it.unimi.dsi.fastutil.objects.ObjectLinkedOpenHashSet;
import it.unimi.dsi.fastutil.objects.ObjectOpenCustomHashSet;
import it.unimi.dsi.fastutil.objects.ObjectOpenHashSet;
import it.unimi.dsi.fastutil.objects.ObjectRBTreeSet;
import it.unimi.dsi.fastutil.objects.ReferenceArrayList;
import it.unimi.dsi.fastutil.objects.ReferenceOpenHashSet;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collection;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.IdentityHashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.Set;
import java.util.TreeSet;
import java.util.WeakHashMap;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.Function;
import java.util.function.Supplier;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import lib.Init;

public class Copy {
    record Key(String name) {
    }

    /** A collection that fills itself only as it is read. */
    static class Lazy extends ArrayList<String> {
        @Override
        public Object[] toArray() {
            return new Object[] {"late"};
        }

        @Override
        public Iterator<String> iterator() {
            return List.of("late").iterator();
        }
    }

    /** A set whose own {@code add} the constructor calls. */
    static class Rejecting extends ObjectOpenHashSet<String> {
        Rejecting(Set<String> source) {
            super(source);
        }

        @Override
        public boolean add(String element) {
            return false;
        }
    }

    static class Plain extends ObjectArrayList<String> {
        Plain(List<String> source) {
            super(source);
        }
    }

    static class Named extends ObjectArraySet<String> {
        @Override
        public String toString() {
            return "mine";
        }
    }

    static class Counting extends ObjectOpenHashSet<String> {
        @Override
        public String toString() {
            return "Counting(" + size() + ")";
        }
    }

    static class Tagged extends ObjectLinkedOpenHashSet<String> {
        @Override
        public String toString() {
            return "T" + super.toString();
        }
    }

    /** A {@code super.toString()} below runs the jar superclass's method. */
    static class Twice extends Counting {
        @Override
        public String toString() {
            return "Twice " + super.toString();
        }
    }

    static class Between extends Named {
    }

    static class Below extends Between {
        String own() {
            return super.toString();
        }

        String ownRef() {
            Supplier<String> text = super::toString;
            return text.get();
        }
    }

    static class Walked extends ObjectArraySet<String> {
        @Override
        public ObjectIterator<String> iterator() {
            return ObjectIterators.singleton("late");
        }

        @Override
        public int size() {
            return 1;
        }

        @Override
        public String toString() {
            return "walked";
        }
    }

    record Holder(Set<String> set) {
    }

    private static <S extends Set<String>> S withA(S set) {
        set.add("a");
        return set;
    }

    private static String texts(Set<String> set) {
        return "x" + set + " " + String.valueOf((Object) set) + " " + Objects.toString(set) + " "
                + new StringBuilder().append(set) + " " + set.toString();
    }

    private static String nestedTexts(Set<String> set) {
        return List.of(set) + " " + new Holder(set) + " " + Optional.of(set) + " "
                + Map.of("k", set) + " " + new HashMap<>(Map.of("k", set));
    }

    public static String ownText() {
        return texts(withA(new Named()));
    }

    public static String ownTextNested() {
        return nestedTexts(withA(new Named()));
    }

    public static String ownTextOpenSet() {
        Set<String> set = withA(new Counting());
        return texts(set) + " " + nestedTexts(set);
    }

    public static String ownTextSuper() {
        Set<String> set = withA(new Tagged());
        return texts(set) + " " + nestedTexts(set);
    }

    public static String ownTextWalked() {
        Set<String> set = withA(new Walked());
        return texts(set) + " " + nestedTexts(set);
    }

    public static String ownTextView() {
        Set<String> view = Collections.unmodifiableSet(withA(new Named()));
        return texts(view) + " " + nestedTexts(view);
    }

    public static String superIntoOwnText() {
        Set<String> set = withA(new Twice());
        return texts(set) + " " + nestedTexts(set);
    }

    public static String superIntoInheritedText() {
        Below set = withA(new Below());
        return set.own() + " " + set.ownRef() + " " + new Below().own();
    }

    public static String boolsFromMethodRefs() {
        var empty = Stream.of("").collect(Collectors.toMap(k -> k, String::isEmpty));
        var parsed = new HashMap<String, Boolean>();
        parsed.computeIfAbsent("true", Boolean::parseBoolean);
        var boxed = Stream.of("true").collect(Collectors.toMap(k -> k, Boolean::valueOf));
        var equal = Stream.of("no").collect(Collectors.toMap(k -> k, "true"::equals));
        var first = new Object2BooleanOpenHashMap<>(empty);
        var second = new Object2BooleanOpenHashMap<>(parsed);
        var third = new Object2BooleanOpenHashMap<>(boxed);
        var fourth = new Object2BooleanOpenHashMap<>(equal);
        return first.size() + " " + first.getBoolean("") + " " + second.getBoolean("true") + " "
                + third.getBoolean("true") + " " + fourth.size() + " " + fourth.getBoolean("no");
    }

    public static String numbersFromMethodRefs() {
        var shorts = new Object2ShortOpenHashMap<>(
                Stream.of("-300").collect(Collectors.toMap(k -> k, Short::parseShort)));
        var boxedShorts = new Object2ShortOpenHashMap<>(
                Stream.of("7").collect(Collectors.toMap(k -> k, Short::valueOf)));
        var bytes = new Object2ByteOpenHashMap<>(
                Stream.of("-7").collect(Collectors.toMap(k -> k, Byte::parseByte)));
        var boxedBytes = new Object2ByteOpenHashMap<>(
                Stream.of("5").collect(Collectors.toMap(k -> k, Byte::valueOf)));
        var chars = new Object2CharOpenHashMap<>(
                Stream.of(1).collect(Collectors.toMap(k -> k, "ab"::charAt)));
        return shorts.size() + " " + shorts.containsKey("-300") + " " + boxedShorts.size() + " "
                + bytes.size() + " " + boxedBytes.size() + " " + chars.size() + " "
                + chars.containsKey(1);
    }

    public static String floatsFromMethodRefs() {
        var parsed = new Object2FloatOpenHashMap<>(
                Stream.of("0.1").collect(Collectors.toMap(k -> k, Float::parseFloat)));
        var sums = new HashMap<String, Float>();
        sums.merge("a", 0.1f, Float::sum);
        sums.merge("a", 0.2f, Float::sum);
        var summed = new Object2FloatOpenHashMap<>(sums);
        var largest = new Object2FloatOpenHashMap<>(
                Stream.of(1.5f, 2.5f).collect(Collectors.toMap(k -> "a", k -> k, Math::max)));
        return parsed.size() + " " + summed.size() + " " + summed.containsKey("a") + " "
                + largest.size();
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static String byteValuesFromShorts() {
        Map source = new HashMap();
        source.put("a", (short) 1);
        try {
            return new Object2ByteOpenHashMap<>((Map<String, Byte>) source).size() + "";
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static String shortValuesFromWideInts() {
        Map source = new HashMap();
        source.put("a", 100000);
        try {
            return new Object2ShortOpenHashMap<>((Map<String, Short>) source).size() + "";
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static String floatValuesFromDoubles() {
        Map source = new HashMap();
        source.put("a", 0.1);
        try {
            return new Object2FloatOpenHashMap<>((Map<String, Float>) source).size() + "";
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static String boolValuesFromStrings() {
        Map source = new HashMap();
        source.put("a", "true");
        try {
            return new Object2BooleanOpenHashMap<>((Map<String, Boolean>) source).size() + "";
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String openSet() {
        Set<String> copy = new ObjectOpenHashSet<>(List.of("a"));
        return copy.contains("a") + " " + copy.contains("b") + " " + copy.size();
    }

    public static String openSetDuplicates() {
        Set<String> copy = new ObjectOpenHashSet<>(List.of("a", "a", "b"));
        return copy.contains("a") + " " + copy.contains("b") + " " + copy.size();
    }

    public static String openSetLoadFactor() {
        Set<String> copy = new ObjectOpenHashSet<>(List.of("a"), 0.5f);
        return copy.contains("a") + " " + copy.size();
    }

    public static String openSetAfter() {
        List<String> source = new ArrayList<>(List.of("a"));
        Set<String> copy = new ObjectOpenHashSet<>(source);
        source.add("s");
        boolean added = copy.add("a");
        copy.add("b");
        return added + " " + copy.contains("s") + " " + copy.size() + " " + source.size();
    }

    public static String linkedSetOrder() {
        return new ArrayList<>(new ObjectLinkedOpenHashSet<>(List.of("c", "a", "c", "b"))).toString();
    }

    public static String arraySetOrder() {
        return new ArrayList<>(new ObjectArraySet<>(List.of("c", "a", "c", "b"))).toString();
    }

    public static String listRecords() {
        List<Key> copy = new ObjectArrayList<>(List.of(new Key("a"), new Key("b")));
        return copy.indexOf(new Key("b")) + " " + copy.contains(new Key("a")) + " "
                + copy.contains(new Key("c"));
    }

    public static String list() {
        List<String> copy = new ObjectArrayList<>(List.of("a", "b", "a"));
        return new ArrayList<>(copy) + " " + copy.size() + " " + copy.get(1) + " " + copy.indexOf("a") + " "
                + copy.lastIndexOf("a") + " " + copy.contains("b");
    }

    public static String listAfter() {
        List<String> source = new ArrayList<>(List.of("a"));
        List<String> copy = new ObjectArrayList<>(source);
        source.add("s");
        copy.add("b");
        return new ArrayList<>(copy) + " " + source;
    }

    public static String setText() {
        Set<String> set = new ObjectLinkedOpenHashSet<>(List.of("b", "a"));
        return set.toString() + new ObjectArraySet<>(List.of()).toString();
    }

    public static String listNull() {
        return new ObjectArrayList<>(Arrays.asList("a", null)).toString();
    }

    public static String listFromHashSet() {
        Set<String> source = new HashSet<>();
        source.add("zebra");
        source.add("b");
        source.add("a");
        return new ObjectArrayList<>(source).toString();
    }

    public static String listFromLinkedHashSet() {
        return new ObjectArrayList<>(new LinkedHashSet<>(List.of("c", "a", "b"))).toString();
    }

    public static String listFromTreeSet() {
        return new ObjectArrayList<>(new TreeSet<>(List.of("c", "a", "b"))).toString();
    }

    public static String listFromKeySet() {
        Map<String, Integer> map = new LinkedHashMap<>();
        map.put("c", 1);
        map.put("a", 2);
        return new ObjectArrayList<>(map.keySet()).toString();
    }

    public static String listFromWrappers() {
        List<String> first = new ObjectArrayList<>(Collections.unmodifiableList(List.of("a")));
        List<String> second = new ObjectArrayList<>(Arrays.asList("b", "c"));
        return new ArrayList<>(first) + " " + new ArrayList<>(second);
    }

    public static String setFromFastutil() {
        Set<String> copy = new ObjectLinkedOpenHashSet<>(new ObjectArrayList<>(List.of("b", "a", "b")));
        return new ArrayList<>(new ObjectArrayList<>(copy)) + " " + copy.size();
    }

    public static String fromEmptyFastutil() {
        List<String> list = new ObjectArrayList<>(new ObjectArrayList<String>());
        Set<String> set = new ObjectOpenHashSet<>(new ObjectOpenHashSet<String>());
        list.add("a");
        return new ArrayList<>(list) + " " + set.size();
    }

    public static String emptySource() {
        Set<String> set = new ObjectOpenHashSet<>(List.of());
        Set<String> tree = new ObjectRBTreeSet<>(new ArrayList<String>());
        set.add("a");
        return set.size() + " " + tree.size();
    }

    public static String immutableList() {
        List<String> copy = new ObjectImmutableList<>(List.of("a", "b"));
        return new ArrayList<>(copy) + " " + copy.get(1) + " " + copy.size();
    }

    public static String intSet() {
        IntOpenHashSet copy = new IntOpenHashSet(List.of(3, 1, 3));
        return copy.contains(3) + " " + copy.contains(2) + " " + copy.size();
    }

    public static String intLinkedSet() {
        return new ArrayList<>(new IntLinkedOpenHashSet(List.of(3, 1, 3))).toString();
    }

    public static String intList() {
        IntArrayList copy = new IntArrayList(List.of(3, 1, 3));
        return new ArrayList<>(copy) + " " + copy.getInt(1) + " " + copy.indexOf(3) + " " + copy.contains(1);
    }

    public static String intListFromFastutil() {
        IntArrayList source = new IntArrayList();
        source.add(5);
        source.add(6);
        IntArrayList copy = new IntArrayList(source);
        return new ArrayList<>(copy) + " " + new IntOpenHashSet(source).contains(6);
    }

    public static String emptyArrays() {
        List<String> list = new ObjectArrayList<>(new String[0]);
        Set<String> set = new ObjectOpenHashSet<>(new String[0]);
        return list.size() + " " + set.size();
    }

    public static String unusedArrays() {
        String[] array = {"a"};
        List<String> list = new ObjectArrayList<>(array, 0, 0);
        Set<String> set = new ObjectOpenHashSet<>(array, 1, 0);
        Set<String> arraySet = new ObjectArraySet<>(array, 0);
        return list.size() + " " + set.size() + " " + arraySet.size();
    }

    public static String subclassEmptySource() {
        List<String> copy = new Plain(List.of());
        return copy.size() + "";
    }

    // Everything below is counted, not answered.

    public static String listArray() {
        return new ObjectArrayList<>(new String[] {"a"}).toString();
    }

    public static String listArrayRange() {
        return new ObjectArrayList<>(new String[] {"a", "b"}, 1, 1).toString();
    }

    public static String setArray() {
        return new ObjectArraySet<>(new String[] {"a"}).toString();
    }

    public static String intArray() {
        return new IntArrayList(new int[] {1}).toString();
    }

    public static String setIterator() {
        return new ObjectOpenHashSet<>(List.of("a").iterator()).toString();
    }

    public static String listIterator() {
        return new ObjectArrayList<>(List.of("a").iterator()).toString();
    }

    public static String referenceSet() {
        Set<String> copy = new ReferenceOpenHashSet<>(List.of("a"));
        return copy.contains(new String("a")) + "";
    }

    public static String referenceList() {
        List<String> copy = new ReferenceArrayList<>(List.of("a"));
        return copy.contains(new String("a")) + "";
    }

    public static String treeSet() {
        return new ObjectRBTreeSet<>(List.of("b", "a")).toString();
    }

    public static String treeSetFromSorted() {
        TreeSet<String> source = new TreeSet<>(String.CASE_INSENSITIVE_ORDER);
        return new ObjectRBTreeSet<>(source).add("a") + "";
    }

    public static String setRecords() {
        Set<Key> copy = new ObjectLinkedOpenHashSet<>(List.of(new Key("a"), new Key("a")));
        return copy.size() + " " + copy.contains(new Key("a"));
    }

    public static String strategySet() {
        Hash.Strategy<String> strategy = new Hash.Strategy<String>() {
            public int hashCode(String key) {
                return 0;
            }

            public boolean equals(String a, String b) {
                return true;
            }
        };
        return new ObjectOpenCustomHashSet<>(List.of("a", "b"), strategy).size() + "";
    }

    public static String subclassAdd() {
        return new Rejecting(Set.of("a")).size() + "";
    }

    public static String changedSource() {
        Map<String, Integer> map = new LinkedHashMap<>();
        Init.change(map);
        return new ObjectArrayList<>(map.keySet()).toString();
    }

    public static String lazySource() {
        return new ObjectArrayList<>(new Lazy()).toString();
    }

    public static String fromNull() {
        try {
            return new ObjectArrayList<>((List<String>) null).toString();
        } catch (NullPointerException e) {
            return "NPE";
        }
    }

    public static String intFromNull() {
        try {
            return new IntArrayList(Arrays.asList(1, null)).toString();
        } catch (NullPointerException e) {
            return "NPE";
        }
    }

    @SuppressWarnings("unchecked")
    public static String intFromStrings() {
        try {
            return new IntOpenHashSet((List<Integer>) (List<?>) List.of("a")).size() + "";
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    static class Bag extends ObjectOpenHashSet<String> {
    }

    /** A set that walks something else than what it holds. */
    static class Late extends ObjectArraySet<String> {
        @Override
        public ObjectIterator<String> iterator() {
            return ObjectIterators.singleton("late");
        }
    }

    /** A set that walks none of what it holds. */
    static class Sizeless extends ObjectOpenHashSet<String> {
        @Override
        public int size() {
            return 0;
        }
    }

    public static String subclassIterator() {
        Late set = new Late();
        set.add("a");
        return set.toString();
    }

    public static String subclassIteratorNested() {
        Late set = new Late();
        set.add("a");
        return List.of(set).toString();
    }

    public static String subclassSize() {
        Sizeless set = new Sizeless();
        set.add("a");
        return set.toString();
    }

    @SuppressWarnings("unchecked")
    public static String intKeysFromStrings() {
        Map<Object, Object> source = new HashMap<>();
        source.put("b", "1");
        try {
            return new Int2ObjectOpenHashMap<>((Map) source).size() + "";
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    @SuppressWarnings("unchecked")
    public static String intValuesFromStrings() {
        Map<Object, Object> source = new Object2ObjectOpenHashMap<>();
        source.put("b", "1");
        try {
            return new Object2IntOpenHashMap<>((Map) source).size() + "";
        } catch (ClassCastException e) {
            return "CCE";
        }
    }

    public static String intValuesFromNull() {
        Map<String, Integer> source = new HashMap<>();
        source.put("b", null);
        try {
            return new Object2IntOpenHashMap<>(source).size() + "";
        } catch (NullPointerException e) {
            return "NPE";
        }
    }

    public static String intMapsFromMaps() {
        Map<Integer, String> keys = new HashMap<>();
        keys.put(7, null);
        Map<String, Integer> values = new HashMap<>();
        values.put(null, 3);
        Map<Integer, String> byKey = new Int2ObjectOpenHashMap<>(keys);
        Map<String, Integer> byValue = new Object2IntOpenHashMap<>(values);
        return byKey.containsKey(7) + " " + byKey.get(7) + " " + byValue.get(null);
    }

    private static List<String> words() {
        return List.of("d", "b", "e", "a", "c");
    }

    private static Set<String> filled(Set<String> set) {
        set.addAll(words());
        return set;
    }

    public static String arraySetFromHashSet() {
        return new ObjectArraySet<>(new HashSet<>(words())).toString();
    }

    public static String linkedSetFromHashSet() {
        return new ObjectLinkedOpenHashSet<>(new HashSet<>(words())).toString();
    }

    public static String arraySetFromCollector() {
        return new ObjectArraySet<>(words().stream().collect(Collectors.toSet())).toString();
    }

    public static String arraySetFromKeySet() {
        return new ObjectArraySet<>(filled(ConcurrentHashMap.newKeySet())).size() + "";
    }

    public static String listFromKeySetView() {
        return new ObjectArrayList<>(
                Collections.unmodifiableSet(filled(ConcurrentHashMap.newKeySet()))).size() + "";
    }

    public static String arraySetFromCopyOf() {
        return new ObjectArraySet<>(Set.copyOf(words())).size() + "";
    }

    public static String listFromCopyOf() {
        return new ObjectArrayList<>(Set.copyOf(List.of("d", "b"))).size() + "";
    }

    public static String arraySetFromSmallKeySet() {
        Set<String> source = ConcurrentHashMap.newKeySet();
        source.add("a");
        return new ObjectArraySet<>(source).toString();
    }

    public static String arraySetFromMapSet() {
        return new ObjectArraySet<>(filled(Collections.newSetFromMap(new HashMap<>())))
                .toString();
    }

    public static String arraySetFromIdentitySet() {
        return new ObjectArraySet<>(filled(Collections.newSetFromMap(new IdentityHashMap<>())))
                .size() + "";
    }

    public static String linkedSetFromSetOf() {
        return new ObjectLinkedOpenHashSet<>(Set.of("d", "b", "a")).size() + "";
    }

    public static String arraySetFromObjects() {
        Set<Object> source = new HashSet<>(List.of(new Object(), new Object(), new Object()));
        return new ObjectArraySet<>(source).size() + "";
    }

    public static String setOptionalRecords() {
        return new ObjectArraySet<>(List.of(Optional.of(new Key("a")), Optional.of(new Key("a"))))
                .size() + "";
    }

    public static String listOptionalRecords() {
        return new ObjectArrayList<>(List.of(Optional.of(new Key("a"))))
                .indexOf(Optional.of(new Key("a"))) + "";
    }

    public static String listNestedOptionalRecords() {
        return new ObjectArrayList<>(List.of(Optional.of(Optional.of(new Key("a")))))
                .contains(Optional.of(Optional.of(new Key("a")))) + "";
    }

    public static String setOptionalStrings() {
        return new ObjectArraySet<>(
                List.of(Optional.of("a"), Optional.of("a"), Optional.<String>empty()))
                .size() + "";
    }

    public static String subclassEmpty() {
        return new Bag().toString();
    }

    public static String subclassFilled() {
        Bag bag = new Bag();
        bag.add("a");
        return bag + " " + String.valueOf((Object) bag) + " " + new StringBuilder().append(bag);
    }

    public static String subclassNested() {
        Bag bag = new Bag();
        bag.add("a");
        return List.of(bag) + " " + Collections.unmodifiableSet(bag);
    }

    public static String openSetFromSetOf() {
        Set<String> copy = new ObjectOpenHashSet<>(Set.of("d", "b", "a"));
        return copy.size() + " " + copy.contains("b") + " " + copy.contains("c");
    }

    public static String openSetFromKeySet() {
        Set<String> source = ConcurrentHashMap.newKeySet();
        source.addAll(words());
        Set<String> copy = new ObjectOpenHashSet<>(source);
        return copy.size() + " " + copy.contains("b");
    }

    public static String openSetFromOpenSet() {
        Set<String> copy = new ObjectOpenHashSet<>(new ObjectOpenHashSet<>(words()));
        return copy.size() + " " + copy.contains("b");
    }

    public static String listFromSmallOpenSet() {
        return new ObjectArrayList<>(new ObjectOpenHashSet<>(List.of("a"))).toString();
    }

    public static String listFromOpenSet() {
        return new ObjectArrayList<>(new ObjectOpenHashSet<>(words())).toString();
    }

    public static String linkedSetFromOpenSet() {
        return new ObjectLinkedOpenHashSet<>(new ObjectOpenHashSet<>(words())).toString();
    }

    public static String arraySetFromOpenSet() {
        return new ObjectArraySet<>(new ObjectOpenHashSet<>(words())).toString();
    }

    public static String intListFromOpenSet() {
        return new IntArrayList(new IntOpenHashSet(List.of(100, 3, 17))).toString();
    }

    public static String listRefFromOpenSet() {
        Function<Collection<String>, ObjectArrayList<String>> make = ObjectArrayList::new;
        return make.apply(new ObjectOpenHashSet<>(words())).toString();
    }

    public static String openSetText() {
        return new ObjectOpenHashSet<>(words()).toString();
    }

    public static String openSetWalked() {
        return new ArrayList<>(new ObjectOpenHashSet<>(words())).toString();
    }

    public static String subclassText() {
        Bag bag = new Bag();
        bag.addAll(words());
        return bag.toString();
    }

    public static String openMapFromOpenMap() {
        Map<String, String> source = new Object2ObjectOpenHashMap<>();
        source.put("d", "x");
        source.put("b", "y");
        Map<String, String> copy = new Object2ObjectOpenHashMap<>(source);
        return copy.size() + " " + copy.get("b");
    }

    public static String intSetFromOpenSet() {
        IntOpenHashSet copy = new IntOpenHashSet(new IntOpenHashSet(List.of(100, 3, 17)));
        return copy.size() + " " + copy.contains(3);
    }

    public static void main(String[] args) throws Exception {
        for (var method : Copy.class.getDeclaredMethods()) {
            if (method.getParameterCount() == 0 && method.getReturnType() == String.class
                    && java.lang.reflect.Modifier.isStatic(method.getModifiers())) {
                System.out.println(method.getName() + "=" + method.invoke(null));
            }
        }
    }
}
