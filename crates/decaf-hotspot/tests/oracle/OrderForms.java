// The body of a mod's onInitialize (`gamemodel_carriers.rs`): one table each, registered from in
// one form. `without`: every row of the case is in one run. `fixed`: no row is in any.
// The test writes a number for DRAWS, so that the identity hashes of its launches differ.
interface Body { void run() throws Exception; }
class T {
    static class Kind { final String id; Kind(String id) { this.id = id; } }
    static final String[] IDS = { "m", "c", "k", "a", "z", "f", "q", "b", "x", "e" };
    static String at;
    static void reg(String id) {
        Identifier key = Identifier.fromNamespaceAndPath("demo", at + "/" + id);
        Registry.register(BuiltInRegistries.CUSTOM_STAT, key, key);
    }
    static void c(String name, Body body) throws Exception { at = name; reg("fence"); at = name + "/in"; body.run(); }
    static void without(String name, Body body) throws Exception { c("without_" + name, body); }
    static void fixed(String name, Body body) throws Exception { c("fixed_" + name, body); }
    static List<Kind> kinds(int n) {
        List<Kind> all = new ArrayList<>();
        for (int i = 0; i < n; i++) all.add(new Kind(IDS[i]));
        return all;
    }
    static Set<Kind> set(int n) { return new HashSet<>(kinds(n)); }
    static <M extends Map<Kind, String>> M map(M to, int n) {
        for (Kind kind : kinds(n)) to.put(kind, kind.id);
        return to;
    }
    static Set<Kind> identity(int n, int room) {
        Set<Kind> all = Collections.newSetFromMap(new IdentityHashMap<>(room));
        all.addAll(kinds(n));
        return all;
    }
    static void rest(Iterator<Kind> it) { if (it.hasNext()) { reg(it.next().id); rest(it); } }
    static void deep(Iterator<Kind> it, int depth) { if (depth == 0) reg(it.next().id); else deep(it, depth - 1); }
}
for (int i = DRAWS; i > 0; i--) System.identityHashCode(new Object());

// A table that was of one key at the first look (review-order N2), and loops over one set (N3).
T.without("grown", () -> {
    Set<T.Kind> s = new HashSet<>();
    s.add(new T.Kind("only"));
    for (T.Kind k : s) T.reg(k.id);
    s.addAll(T.kinds(10));
    for (T.Kind k : s) T.reg("again_" + k.id);
});
T.without("grown_inside", () -> {
    Map<Object, String> m = new HashMap<>(64);
    m.put("p", "p");
    m.put("o", "o");
    for (int pass = 0; pass < 2; pass++) {
        for (String id : m.values()) T.reg(pass + id);
        for (T.Kind k : T.kinds(10)) m.put(k, k.id);
    }
});
T.without("three_loops", () -> {
    Set<T.Kind> s = T.set(10);
    for (T.Kind k : s) T.reg("z_" + k.id);
    for (T.Kind k : s) T.reg("n_" + k.id);
    for (T.Kind k : s) { T.reg("y_" + k.id); T.reg("b_" + k.id); }
    s.forEach(k -> { for (String part : List.of("top", "side")) T.reg(part + "_" + k.id); });
});

// The body moves another iterator (review-order-2 B1).
T.without("moves_another", () -> {
    Iterator<String> names = Arrays.asList(T.IDS).iterator();
    T.map(new HashMap<>(), 10).forEach((k, id) -> { names.next(); T.reg(id); });
});
T.without("stream_moves_another", () -> {
    Iterator<String> names = Arrays.asList(T.IDS).iterator();
    T.set(10).stream().forEach(k -> { names.next(); T.reg(k.id); });
});
T.without("moves_the_outer", () -> {
    Map<T.Kind, String> m = T.map(new HashMap<>(), 10);
    Iterator<String> outer = List.of("p", "q", "r").iterator();
    BiConsumer<T.Kind, String> moves = (k, id) -> { if (outer.hasNext()) outer.next(); T.reg(id); };
    while (outer.hasNext()) { outer.next(); m.forEach(moves); }
});

// Repeated passes over one table, each for what is ready (review-order-2 B3).
T.without("passes", () -> {
    Map<T.Kind, String> m = T.map(new HashMap<>(), 10);
    int[] pass = new int[1];
    while (pass[0] < 10) { m.forEach((k, id) -> { if (id.equals(T.IDS[pass[0]])) T.reg(id); }); pass[0]++; }
});
T.without("passes_of_one_lambda", () -> {
    Map<T.Kind, String> m = T.map(new HashMap<>(), 10);
    int[] pass = new int[1];
    BiConsumer<T.Kind, String> ready = (k, id) -> { if (id.equals(T.IDS[pass[0] / 2])) T.reg(pass[0] % 2 + id); };
    for (; pass[0] < 20; pass[0]++) m.forEach(ready);
});
T.without("passes_of_for", () -> {
    Set<T.Kind> s = T.set(10);
    for (int pass = 0; pass < 10; pass++) for (T.Kind k : s) if (k.id.equals(T.IDS[pass])) T.reg(k.id);
});

// The table is emptied, or asked whether there is more, while it is walked (review-order-3 B1).
T.without("identity_removeif", () -> T.identity(10, 32).removeIf(k -> { T.reg(k.id); return true; }));
T.without("identity_removeif_three", () -> T.identity(3, 2).removeIf(k -> { T.reg(k.id); return true; }));
T.without("identity_drained", () -> {
    for (Iterator<T.Kind> it = T.identity(10, 32).iterator(); it.hasNext();) { T.Kind k = it.next(); it.remove(); T.reg(k.id); }
});
T.without("identity_drained_after", () -> {
    for (Iterator<T.Kind> it = T.identity(10, 32).iterator(); it.hasNext();) { T.Kind k = it.next(); T.reg(k.id); it.remove(); }
});
T.without("identity_hasnext", () -> {
    int[] last = new int[1];
    for (Iterator<T.Kind> it = T.identity(10, 32).iterator(); it.hasNext();) {
        T.Kind k = it.next();
        T.reg("a_" + k.id);
        if (!it.hasNext()) last[0]++;
        T.reg("b_" + k.id);
    }
});
T.without("hashtable_hasnext", () -> {
    int[] last = new int[1];
    for (Enumeration<T.Kind> it = T.map(new Hashtable<>(), 10).keys(); it.hasMoreElements();) {
        T.Kind k = it.nextElement();
        T.reg("a_" + k.id);
        if (!it.hasMoreElements()) last[0]++;
        T.reg("b_" + k.id);
    }
});

// The first element is taken, and the walk starts again (review-order-3 B2).
T.without("first_of_foreach", () -> {
    Map<T.Kind, String> m = T.map(new HashMap<>(), 10);
    T.Kind[] done = new T.Kind[1];
    while (!m.isEmpty()) {
        m.forEach((k, id) -> { if (done[0] == null) { T.reg(id); done[0] = k; } });
        m.remove(done[0]);
        done[0] = null;
    }
});
T.without("first_of_identity_foreach", () -> {
    Map<T.Kind, String> m = T.map(new IdentityHashMap<>(), 10);
    T.Kind[] done = new T.Kind[1];
    BiConsumer<T.Kind, String> first = (k, id) -> { if (done[0] == null) { T.reg(id); done[0] = k; } };
    while (!m.isEmpty()) { m.forEach(first); m.remove(done[0]); done[0] = null; }
});
T.without("break", () -> {
    Set<T.Kind> s = T.set(10);
    while (!s.isEmpty()) for (T.Kind k : s) { T.reg(k.id); s.remove(k); break; }
});
T.without("break_then_register", () -> {
    Set<T.Kind> s = T.set(10);
    Set<String> have = new HashSet<>();
    while (!s.isEmpty()) {
        T.Kind found = null;
        for (T.Kind k : s) if (k.id.compareTo("k") < 0 || have.contains("a")) { found = k; break; }
        T.reg(found.id);
        have.add(found.id);
        s.remove(found);
    }
});
T.without("break_when_ready", () -> {
    Set<T.Kind> s = T.set(10);
    Set<String> have = new HashSet<>();
    while (!s.isEmpty()) {
        for (T.Kind k : s) if (k.id.compareTo("k") < 0 || have.contains("a")) { T.reg(k.id); have.add(k.id); s.remove(k); break; }
    }
});
T.without("iterator_next_again", () -> {
    Set<T.Kind> s = T.set(10);
    while (!s.isEmpty()) { T.Kind k = s.iterator().next(); s.remove(k); T.reg(k.id); }
});

// What the first element of a group registers for all of it (review-order-3 B3).
T.without("group_first", () -> {
    Set<String> groups = new HashSet<>();
    for (T.Kind k : T.set(6)) { if (groups.add("g")) T.reg("group"); T.reg(k.id); }
});
T.without("group_computed", () -> {
    Map<Character, String> groups = new HashMap<>();
    for (T.Kind k : T.set(8)) {
        groups.computeIfAbsent((char) (k.id.charAt(0) & 1), g -> { T.reg("tab_" + (int) g); return "x"; });
        T.reg(k.id);
    }
});
T.without("group_base", () -> {
    Set<String> have = new HashSet<>();
    for (T.Kind k : T.set(6)) {
        String base = k.id.compareTo("h") < 0 ? "base_low" : "base_high";
        if (have.add(base)) T.reg(base);
        T.reg(k.id);
    }
});

// Two entries, gone before the first look (review-order-3 N1).
T.without("two_drained", () -> {
    for (Iterator<T.Kind> it = T.set(2).iterator(); it.hasNext();) { T.Kind k = it.next(); it.remove(); T.reg(k.id); }
});
T.without("two_identity_removeif", () -> T.identity(2, 8).removeIf(k -> { T.reg(k.id); return true; }));
T.without("two_concurrent_drained", () -> {
    var m = T.map(new java.util.concurrent.ConcurrentHashMap<>(), 2);
    for (Iterator<T.Kind> it = m.keySet().iterator(); it.hasNext();) { T.Kind k = it.next(); it.remove(); T.reg(k.id); }
});

// The JDK's other ways through a table.
T.without("goes_on_later", () -> {
    Iterator<T.Kind> all = T.set(10).iterator();
    for (int i = 0; i < 4 && all.hasNext(); i++) T.reg(all.next().id);
    T.reg("between");
    while (all.hasNext()) T.reg(all.next().id);
});
T.without("try_advance", () -> {
    Spliterator<T.Kind> all = T.set(10).spliterator();
    while (all.tryAdvance(k -> T.reg(k.id)));
});
T.without("concurrent_resized", () -> {
    var m = T.map(new java.util.concurrent.ConcurrentHashMap<>(), 10);
    boolean[] grown = new boolean[1];
    m.forEach((k, id) -> {
        if (!grown[0]) for (int i = 0; i < 200; i++) m.put(new T.Kind("more" + i), "more");
        grown[0] = true;
        if (!id.equals("more")) T.reg(id);
    });
});
T.without("concurrent_task", () -> T.map(new java.util.concurrent.ConcurrentHashMap<>(), 10)
    .forEach(Long.MAX_VALUE, (k, id) -> T.reg(id)));
T.without("add_all", () -> new AbstractCollection<T.Kind>() {
    public boolean add(T.Kind k) { T.reg(k.id); return true; }
    public Iterator<T.Kind> iterator() { return Collections.emptyIterator(); }
    public int size() { return 0; }
}.addAll(T.set(10)));
T.without("replace_all", () -> T.map(new HashMap<>(), 10).replaceAll((k, id) -> { T.reg(id); return id; }));
T.without("weak", () -> {
    List<T.Kind> kept = T.kinds(10);
    Map<T.Kind, String> m = new WeakHashMap<>();
    for (T.Kind k : kept) m.put(k, k.id);
    m.forEach((k, id) -> T.reg(id));
    T.reg("kept_" + kept.size());
    for (T.Kind k : m.keySet()) T.reg("again_" + k.id);
});
T.without("recursion", () -> T.rest(T.set(10).iterator()));
T.without("deep", () -> { for (Iterator<T.Kind> it = T.set(10).iterator(); it.hasNext();) T.deep(it, 6); });
T.without("wrapped", () -> { for (T.Kind k : Collections.unmodifiableSet(T.set(10))) T.reg(k.id); });
T.without("salted_set", () -> { for (String id : Set.of(T.IDS)) T.reg(id); });
T.without("salted_two", () -> { for (String id : Set.of("a", "b")) T.reg(id); });
T.without("salted_foreach", () -> Set.of("a", "b").forEach(T::reg));
T.without("identity_strings", () -> {
    Map<String, String> m = new IdentityHashMap<>();
    for (String id : T.IDS) m.put(id, id);
    m.values().forEach(T::reg);
});
T.without("enum_keys", () -> {
    enum Tone { HIGH, LOW, MID }
    Map<Tone, String> tones = new HashMap<>();
    for (Tone tone : Tone.values()) tones.put(tone, tone.name().toLowerCase(Locale.ROOT));
    for (var tone : tones.entrySet()) T.reg(tone.getValue());
});

// Java fixes these.
T.fixed("list", () -> { for (T.Kind k : T.kinds(10)) T.reg(k.id); });
T.fixed("list_foreach", () -> T.kinds(10).forEach(k -> T.reg(k.id)));
T.fixed("list_drained", () -> {
    List<T.Kind> l = T.kinds(10);
    while (!l.isEmpty()) for (T.Kind k : l) { T.reg(k.id); l.remove(k); break; }
});
T.fixed("linked_set", () -> { for (T.Kind k : new LinkedHashSet<>(T.kinds(10))) T.reg(k.id); });
T.fixed("linked_map", () -> {
    Map<T.Kind, String> m = T.map(new LinkedHashMap<>(), 10);
    m.forEach((k, id) -> T.reg(id));
    for (var e : m.entrySet()) T.reg("again_" + e.getValue());
});
T.fixed("linked_drained", () -> {
    for (Iterator<T.Kind> it = new LinkedHashSet<>(T.kinds(10)).iterator(); it.hasNext();) { T.Kind k = it.next(); it.remove(); T.reg(k.id); }
});
T.fixed("tree_map", () -> {
    Map<T.Kind, String> m = T.map(new TreeMap<>(Comparator.comparing((T.Kind k) -> k.id)), 10);
    m.forEach((k, id) -> T.reg(id));
    for (T.Kind k : m.keySet()) T.reg("again_" + k.id);
});
T.fixed("enum_values", () -> {
    enum Tone { MID, LOW, HIGH }
    for (Tone tone : Tone.values()) T.reg(tone.name().toLowerCase(Locale.ROOT));
    Map<Tone, String> tones = new EnumMap<>(Tone.class);
    for (Tone tone : Tone.values()) tones.put(tone, "of_" + tone.ordinal());
    tones.forEach((tone, id) -> T.reg(id));
});
T.fixed("strings", () -> {
    Set<String> s = new HashSet<>(Arrays.asList(T.IDS));
    for (String id : s) T.reg(id);
    Iterator<String> names = Arrays.asList(T.IDS).iterator();
    s.forEach(id -> T.reg(names.next() + "_" + id));
    for (int pass = 0; pass < 10; pass++) for (String id : s) if (id.equals(T.IDS[pass])) T.reg("pass_" + id);
});
T.fixed("concurrent_strings", () -> {
    var m = new java.util.concurrent.ConcurrentHashMap<String, String>();
    for (String id : T.IDS) m.put(id, id);
    for (String id : m.values()) T.reg(id);
    m.forEach((k, id) -> T.reg("again_" + id));
});
T.fixed("identifiers", () -> {
    Set<Identifier> keys = new HashSet<>();
    for (String id : T.IDS) keys.add(Identifier.fromNamespaceAndPath("demo", "key_" + id));
    for (Identifier key : keys) Registry.register(BuiltInRegistries.CUSTOM_STAT, key, key);
});
T.fixed("sorted", () -> Set.of(T.IDS).stream().sorted().forEach(T::reg));
T.fixed("one_key", () -> { for (T.Kind k : T.set(1)) { T.reg("a_" + k.id); T.reg("b_" + k.id); } });
T.fixed("lookups", () -> {
    // Read and filled in a loop, and never asked for an element by its place.
    Map<T.Kind, String> m = new HashMap<>();
    for (T.Kind k : T.kinds(10)) { m.put(k, k.id); T.reg(m.get(k)); }
});
