package demo;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentSkipListMap;
public final class Probe {
  enum Key { A }
  static String ex(Runnable r) { try { r.run(); return "ok"; } catch (Throwable t) { return t.getClass().getSimpleName()+"|"+t.getMessage(); } }
  public static String basic() {
    Map<String,Boolean> m = new LinkedHashMap<>(); Set<String> s = Collections.newSetFromMap(m);
    boolean a=s.add("a"), b=s.add("a"); m.put("b", true);
    String before=s.getClass().getName()+"|"+a+"|"+b+"|"+s.contains("a")+"|"+s.size()+"|"+m.size()+"|"+s+"|"+s.hashCode()+"|"+s.equals(Set.of("a","b"));
    boolean rem=s.remove("a"); m.remove("b");
    return before+"|"+rem+"|"+s.isEmpty()+"|"+m.isEmpty()+"|"+s;
  }
  static String differential(boolean linked) {
    Map<String,Boolean> m = linked ? new LinkedHashMap<>() : new HashMap<>();
    Set<String> s = Collections.newSetFromMap(m);
    s.add("b"); s.add("a");
    String iter = new ArrayList<>(s).toString();
    String before = s.getClass().getSimpleName()+"|"+iter+"|"+s.toString()+"|"+s.hashCode()+"|"+s.equals(new HashSet<>(List.of("a","b")))+"|"+m.size();
    boolean retained = s.retainAll(List.of("a"));
    boolean retainedWrites = m.size()==1 && m.containsKey("a") && !m.containsKey("b");
    boolean removed = s.removeIf("a"::equals);
    boolean removedWrites = m.isEmpty() && s.isEmpty();
    m.put("x", true);
    Iterator<String> mapIt = s.iterator();
    m.put("y", true);
    String cmeMap = ex(mapIt::next);
    Iterator<String> setIt = s.iterator();
    s.add("z");
    String cmeSet = ex(setIt::next);
    String nonEmpty = ex(() -> Collections.newSetFromMap(m));
    return before+"|"+retained+"|"+retainedWrites+"|"+removed+"|"+removedWrites+"|"+cmeMap+"|"+cmeSet+"|"+nonEmpty+"|"+s+"|"+m;
  }
  public static String hashMapDifferential() { return differential(false); }
  public static String linkedMapDifferential() { return differential(true); }
  public static String duplicate() { Map<String,Boolean> m=new HashMap<>(); m.put("x",true); return ex(()->Collections.newSetFromMap(m)); }
  public static String nullMap() { return ex(()->Collections.newSetFromMap(null)); }
  public static String chmExact() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); boolean a=s.add("a"), d=s.add("a"), c=s.contains("a"), r=s.remove("a"), n=s.remove("z"); String e=ex(()->s.add(null)); return a+"|"+d+"|"+c+"|"+r+"|"+n+"|"+s.size()+"|"+s.isEmpty()+"|"+e; }
  public static String chmIterate() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.add("b"); s.add("a"); return s.toString(); }
  public static String chmToArray() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.add("a"); s.toArray(); return "counted"; }
  public static String chmToArrayGenerator() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.add("a"); s.toArray(String[]::new); return "counted"; }
  public static String chmForEach() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.add("a"); StringBuilder b=new StringBuilder(); s.forEach(b::append); return "counted"; }
  public static String chmBulk() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.add("z"); s.add("a"); s.add("m"); boolean a1=s.addAll(List.of("a","b","c")); int n1=s.size(); boolean a2=s.addAll(List.of()); boolean r1=s.removeAll(List.of("z","q")); int n2=s.size(); boolean r2=s.removeAll(List.of("q")); return a1+"|"+n1+"|"+a2+"|"+r1+"|"+n2+"|"+r2+"|"+s.contains("b")+"|"+s.contains("z")+"|"+s.size(); }
  public static String chmRemoveIf() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.add("z"); s.add("a"); s.removeIf(x -> x.equals("a")); return "counted"; }
  public static String chmStream() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.add("a"); s.stream(); return "counted"; }
  public static String chmParallelStream() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.parallelStream(); return "counted"; }
  public static String chmSpliterator() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); s.spliterator(); return "counted"; }
  public static String chmRemoveNull() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); return ex(() -> s.remove(null)); }
  public static String chmContainsNull() { Set<String> s=Collections.newSetFromMap(new ConcurrentHashMap<>()); return ex(() -> s.contains(null)); }
  public static String countedReads() { chmIterate(); chmToArray(); chmToArrayGenerator(); chmForEach(); chmRemoveIf(); chmStream(); chmParallelStream(); chmSpliterator(); return "counted"; }
  public static String identity() { return ex(()->Collections.newSetFromMap(new IdentityHashMap<>())); }
  public static String weak() { return ex(()->Collections.newSetFromMap(new WeakHashMap<>())); }
  public static String concurrent() { return ex(()->Collections.newSetFromMap(new ConcurrentHashMap<>())); }
  public static String skipList() { return ex(()->Collections.newSetFromMap(new ConcurrentSkipListMap<>())); }
  public static String tree() { return ex(()->Collections.newSetFromMap(new TreeMap<>())); }
  public static String enumMap() { return ex(()->Collections.newSetFromMap(new EnumMap<Key,Boolean>(Key.class))); }
  public static String hashtable() { return ex(()->Collections.newSetFromMap(new Hashtable<>())); }
  record Tag(int id) { }
  public static String identityBasic() {
    Tag a = new Tag(1), b = new Tag(2), equalToA = new Tag(1);
    Map<Object,Boolean> m = new IdentityHashMap<>();
    Set<Object> s = Collections.newSetFromMap(m);
    boolean add1 = s.add(a), add2 = s.add(a), add3 = s.add(b), add4 = s.add(equalToA);
    boolean has = s.contains(a), hasEqual = s.contains(new Tag(1)), hasEqualToA = s.contains(equalToA);
    int size = s.size(); boolean empty = s.isEmpty();
    boolean rem1 = s.remove(a), rem2 = s.remove(a), rem3 = s.remove(new Tag(2));
    return s.getClass().getName()+"|"+add1+"|"+add2+"|"+add3+"|"+add4+"|"+has+"|"+hasEqual+"|"+hasEqualToA+"|"+size+"|"+empty+"|"+rem1+"|"+rem2+"|"+rem3+"|"+s.size()+"|"+m.size();
  }
  public static String identityStrings() {
    String lit = "k", copy = new String("k");
    Set<String> s = Collections.newSetFromMap(new IdentityHashMap<>());
    boolean a = s.add(lit), b = s.add(copy), c = s.add("k"), d = s.contains(lit), e = s.contains(copy);
    return a+"|"+b+"|"+c+"|"+s.size()+"|"+d+"|"+e;
  }
  public static String identityWriteThrough() {
    Tag a = new Tag(1), b = new Tag(2);
    Map<Tag,Boolean> m = new IdentityHashMap<>();
    Set<Tag> s = Collections.newSetFromMap(m);
    s.add(a);
    String first = m.size()+"|"+m.get(a)+"|"+m.containsKey(a);
    m.put(b, Boolean.TRUE);
    String second = s.size()+"|"+s.contains(b)+"|"+s.contains(new Tag(2));
    m.remove(a);
    String third = s.contains(a)+"|"+s.size();
    boolean removed = s.remove(b);
    s.add(a); s.clear();
    return first+"|"+second+"|"+third+"|"+removed+"|"+m.isEmpty()+"|"+s.isEmpty()+"|"+m.size();
  }
  public static String identityNulls() {
    Set<Object> s = Collections.newSetFromMap(new IdentityHashMap<>());
    boolean a = s.add(null), b = s.add(null), c = s.contains(null), d = s.remove(null), e = s.remove(null);
    return a+"|"+b+"|"+c+"|"+d+"|"+e+"|"+s.size();
  }
  public static String identityNullValue() {
    Map<Tag,Boolean> m = new IdentityHashMap<>();
    Set<Tag> s = Collections.newSetFromMap(m);
    Tag a = new Tag(1);
    s.add(a); m.put(a, null);
    boolean again = s.add(a);
    boolean removed = s.remove(a);
    m.put(a, null);
    boolean removedNull = s.remove(a);
    return again+"|"+removed+"|"+removedNull+"|"+m.size();
  }
  public static String identityNonEmpty() {
    Map<Tag,Boolean> m = new IdentityHashMap<>();
    m.put(new Tag(1), true);
    return ex(()->Collections.newSetFromMap(m));
  }
  static Set<Tag> identitySet() { Set<Tag> s = Collections.newSetFromMap(new IdentityHashMap<>()); s.add(new Tag(1)); return s; }
  public static String identityIterator() { identitySet().iterator(); return "counted"; }
  public static String identityToString() { String t = identitySet().toString(); return "counted"; }
  public static String identityHashCode() { int h = identitySet().hashCode(); return "counted"; }
  public static String identityEquals() {
    Tag a = new Tag(1);
    Set<Tag> s = Collections.newSetFromMap(new IdentityHashMap<>());
    s.add(a);
    return s.equals(Set.of(new Tag(1))) + "|" + s.equals(Set.of(a)) + "|" + s.equals(s) + "|" + s.equals(Set.of()) + "|" + s.equals(null);
  }
  public static String identityContainsAll() { boolean e = identitySet().containsAll(List.of()); return "counted"; }
  public static String identityAddAll() { Set<Tag> s = identitySet(); s.addAll(List.of(new Tag(2))); return "counted"; }
  public static String identityRemoveAll() { Set<Tag> s = identitySet(); s.removeAll(List.of()); return "counted"; }
  public static String identityRetainAll() { Set<Tag> s = identitySet(); s.retainAll(List.of()); return "counted"; }
  public static String identityStream() { identitySet().stream(); return "counted"; }
  public static String identityForEach() { identitySet().forEach(k -> {}); return "counted"; }
  public static String identityToArray() { Object[] a = identitySet().toArray(); return "counted"; }
  public static String identityRemoveIf() { identitySet().removeIf(k -> true); return "counted"; }
  static Set<Tag> identitySet2() { Set<Tag> s = Collections.newSetFromMap(new IdentityHashMap<>()); s.add(new Tag(1)); s.add(new Tag(2)); return s; }
  public static String identityCopyMany() { List<Tag> l = new ArrayList<>(identitySet2()); return "counted-" + l.get(0).id(); }
  public static String identityHashSetCopy() { Set<Tag> l = new HashSet<>(identitySet2()); return "counted-" + l.size(); }
  public static String identityAddAllInto() { List<Tag> l = new ArrayList<>(); l.addAll(identitySet2()); return "counted-" + l.get(0).id(); }
  public static String identityWrapped() { Set<Tag> u = Collections.unmodifiableSet(identitySet2()); return "counted-" + u.iterator().next().id(); }
  public static String identityValueOf() { return "counted-" + String.valueOf(identitySet2()).length(); }
  public static String identityConcat() { return "counted-" + identitySet2(); }
  static List<Tag> equalList() { return new ArrayList<>(List.of(new Tag(1))); }
  public static String identityArgRemoveAll() { List<Tag> l = equalList(); boolean r = l.removeAll(identitySet()); return "counted-" + r + l.size(); }
  public static String identityArgRetainAll() { List<Tag> l = equalList(); boolean r = l.retainAll(identitySet()); return "counted-" + r + l.size(); }
  public static String identityArgSetRemoveAll() { Set<Tag> s = new HashSet<>(equalList()); boolean r = s.removeAll(identitySet()); return "counted-" + r + s.size(); }
  public static String identityArgSetRetainAll() { Set<Tag> s = new HashSet<>(equalList()); boolean r = s.retainAll(identitySet()); return "counted-" + r + s.size(); }
  public static String identityArgDisjoint() { boolean d = Collections.disjoint(equalList(), identitySet()); return "counted-" + d; }
  public static String identityArgSyncRemoveAll() { List<Tag> l = equalList(); boolean r = l.removeAll(Collections.synchronizedSet(identitySet())); return "counted-" + r + l.size(); }
  public static String identityViewGrown() {
    Set<Tag> id = identitySet(); Set<Tag> u = Collections.unmodifiableSet(id);
    for (int i = 2; i < 30; i++) id.add(new Tag(i));
    return "counted-" + u.size();
  }
  public static String identityViewCollection() { Collection<Tag> u = Collections.unmodifiableCollection(identitySet()); return "counted-" + u.size(); }
  public static String identitySyncGrown() {
    Set<Tag> id = identitySet(); Set<Tag> s = Collections.synchronizedSet(id);
    for (int i = 2; i < 30; i++) id.add(new Tag(i));
    return "counted-" + new ArrayList<>(s).size();
  }
  public static String identitySyncIterator() {
    Set<Tag> id = identitySet(); Set<Tag> s = Collections.synchronizedSet(id);
    for (int i = 2; i < 30; i++) id.add(new Tag(i));
    return "counted-" + s.iterator().next().id();
  }
  public static String identitySyncMembership() {
    Tag a = new Tag(1);
    Set<Tag> id = Collections.newSetFromMap(new IdentityHashMap<>());
    Set<Tag> s = Collections.synchronizedSet(id);
    boolean x = s.add(a), y = s.contains(a), z = s.contains(new Tag(1));
    return x+"|"+y+"|"+z+"|"+s.size()+"|"+id.size();
  }
  // Identity sets handed to code that treats a collection as value-hashed and insertion-ordered.
  static Set<Tag> identitySetOf(Tag... tags) { Set<Tag> s = Collections.newSetFromMap(new IdentityHashMap<>()); for (Tag t : tags) s.add(t); return s; }
  static Set<Tag> syncIdentitySet2() { return Collections.synchronizedSet(identitySet2()); }
  record Logged(int id) {
    static final StringBuilder LOG = new StringBuilder();
    @Override public int hashCode() { LOG.append('h').append(id); return id; }
    @Override public boolean equals(Object o) { return o instanceof Logged l && l.id == id; }
  }
  static Set<Logged> loggedIdentitySet2() {
    Set<Logged> s = Collections.newSetFromMap(new IdentityHashMap<>()); s.add(new Logged(1)); s.add(new Logged(2)); return s;
  }
  public static String identityHashKey() {
    Tag a = new Tag(1); Set<Tag> s = identitySetOf(a);
    Map<Set<Tag>,String> m = new HashMap<>(); m.put(s, "v");
    return "counted-" + m.get(Set.of(a)) + "|" + m.containsKey(Set.of(a));
  }
  public static String identityHashKeySync() {
    Tag a = new Tag(1); Set<Tag> s = Collections.synchronizedSet(identitySetOf(a));
    Map<Set<Tag>,String> m = new HashMap<>(); m.put(s, "v");
    return "counted-" + m.get(Set.of(a));
  }
  public static String identityListHashCode() { return "counted-" + List.of(identitySetOf(new Tag(1))).hashCode(); }
  public static String identityObjectsHash() { return "counted-" + Objects.hash(identitySetOf(new Tag(1))); }
  public static String identityObjectsHashCode() { return "counted-" + Objects.hashCode(identitySetOf(new Tag(1))); }
  public static String identityHashSetOfSets() {
    Tag a = new Tag(1);
    return "counted-" + new HashSet<>(List.of(identitySetOf(a))).contains(Set.of(a));
  }
  public static String identityEmptyHash() {
    Set<Tag> e = identitySetOf();
    Map<Set<Tag>,String> m = new HashMap<>(); m.put(e, "v");
    return m.get(Set.of()) + "|" + e.hashCode() + "|" + Objects.hashCode(e) + "|" + Objects.hash(e) + "|" + List.of(e).hashCode() + "|" + new HashSet<>(List.of(e)).contains(Set.of())
      + "|" + Collections.synchronizedSet(e).hashCode();
  }
  public static String identityNullHash() {
    Set<Tag> n = Collections.newSetFromMap(new IdentityHashMap<>()); n.add(null);
    Map<Set<Tag>,String> m = new HashMap<>(); m.put(n, "v");
    return m.get(Set.of()) + "|" + m.size() + "|" + n.hashCode() + "|" + Objects.hash(n) + "|" + List.of(n).hashCode();
  }
  public static String identityNestedMapOf() { return "counted-" + Map.of("k", identitySet2()).toString(); }
  public static String identityNestedOptional() { return "counted-" + Optional.of(identitySet2()).toString(); }
  public static String identityNestedList() { return "counted-" + List.of(identitySet2()).toString(); }
  public static String identityNestedArrayList() { return "counted-" + new ArrayList<>(List.of(identitySet2())); }
  public static String identityNestedHashMap() { Map<String,Object> m = new HashMap<>(); m.put("k", identitySet2()); return "counted-" + m; }
  public static String identityNestedArraysToString() { return "counted-" + Arrays.toString(new Object[] { identitySet2() }); }
  public static String identityNestedConcat() { return "counted-" + ("" + List.of(identitySet2())); }
  public static String identityNestedEntry() { return "counted-" + Map.entry("k", identitySet2()); }
  public static String identityNestedSync() { return "counted-" + List.of(syncIdentitySet2()); }
  public static String identitySyncToString() { return "counted-" + syncIdentitySet2(); }
  public static String identityNestedSingle() {
    Set<Tag> s = identitySetOf(new Tag(1));
    return Map.of("k", s) + "|" + List.of(s) + "|" + Optional.of(s) + "|" + Map.entry("k", s);
  }
  public static String identityContainsAllHashSet() {
    Set<Logged> h = new HashSet<>(List.of(new Logged(2)));
    return "counted-" + h.containsAll(loggedIdentitySet2()) + "|" + Logged.LOG;
  }
  public static String identityContainsAllList() { return "counted-" + new ArrayList<>(List.of(new Logged(2))).containsAll(loggedIdentitySet2()); }
  public static String identityContainsAllImmutable() { return "counted-" + Set.of(new Logged(2)).containsAll(loggedIdentitySet2()); }
  public static String identityHashSetEquals() { return "counted-" + new HashSet<>(List.of(new Logged(1), new Logged(2))).equals(loggedIdentitySet2()); }
  public static String identityImmutableSetEquals() { return "counted-" + Set.of(new Logged(1), new Logged(2)).equals(loggedIdentitySet2()); }
  public static String identityLinkedHashSetEquals() { return "counted-" + new LinkedHashSet<>(List.of(new Logged(1), new Logged(2))).equals(loggedIdentitySet2()); }
  public static String identityHashSetAddAll() { return "counted-" + new HashSet<Logged>().addAll(loggedIdentitySet2()); }
  public static String identityTreeSetAddAll() { return "counted-" + new TreeSet<Tag>(Comparator.comparingInt(Tag::id)).addAll(identitySet2()); }
  public static String identityCollectionsMax() { return "counted-" + Collections.max(identitySet2(), Comparator.comparingInt(Tag::id)); }
  public static String identityStringJoin() { Set<String> s = Collections.newSetFromMap(new IdentityHashMap<>()); s.add("a"); s.add("b"); return "counted-" + String.join(",", s); }
  public static String identityFrequency() { return "counted-" + Collections.frequency(identitySet2(), new Tag(1)); }
  public static String identityListCopyOf() { return "counted-" + List.copyOf(identitySet2()); }
  public static String identitySetCopyOf() { return "counted-" + Set.copyOf(identitySet2()).size(); }
  public static String identityMapKeyStringify() { Map<Object,String> m = new LinkedHashMap<>(); m.put(identitySet2(), "v"); return "counted-" + m; }
  public static String identityNestedListAdd() { List<Object> l = new ArrayList<>(); l.add(identitySet2()); return "counted-" + l; }
  public static String identityNestedListSet() { List<Object> l = new ArrayList<>(); l.add(null); l.set(0, identitySet2()); return "counted-" + l; }
  public static String identityNestedAsList() { return "counted-" + Arrays.asList(identitySet2()); }
  public static String identityNestedSingletonList() { return "counted-" + Collections.singletonList(identitySet2()); }
  public static String identityNestedSingleton() { return "counted-" + Collections.singleton(identitySet2()); }
  public static String identityNestedSingletonMap() { return "counted-" + Collections.singletonMap("k", identitySet2()); }
  public static String identityNestedOptionalOfNullable() { return "counted-" + Optional.ofNullable(identitySet2()); }
  public static String identityNestedAtomic() { return "counted-" + new java.util.concurrent.atomic.AtomicReference<>(identitySet2()); }
  public static String identityNestedSimpleEntry() { return "counted-" + new AbstractMap.SimpleEntry<>("k", identitySet2()); }
  public static String identityNestedStreamList() { return "counted-" + java.util.stream.Stream.of(identitySet2()).toList(); }
  public static String identityNestedMapOfEntries() { return "counted-" + Map.ofEntries(Map.entry("k", identitySet2())); }
  public static String identityNestedMapOfTwo() { return "counted-" + Map.of("a", identitySet2(), "b", 1).get("a"); }
  public static String identityNestedDeque() { Deque<Object> d = new ArrayDeque<>(); d.add(identitySet2()); return "counted-" + d; }
  public static String identityNestedDeepToString() { return "counted-" + Arrays.deepToString(new Object[] { identitySet2() }); }
  public static String identityNestedFormat() { return "counted-" + String.format("%s", identitySet2()); }
  public static String identityNestedBuilder() { return "counted-" + new StringBuilder().append(identitySet2()); }
  public static String identityNestedObjectsToString() { return "counted-" + Objects.toString(identitySet2()); }
  public static String identityNestedRecord() { record Box(Object v) {} return "counted-" + new Box(identitySet2()); }
  public static String identityNestedHashSetAdd() { Set<Object> h = new HashSet<>(); h.add(identitySet2()); return "counted-" + h.size() + h; }
  public static String identityNestedIter() { List<Object> l = new ArrayList<>(); l.add(identitySet2()); return "counted-" + l.get(0); }
  public static String identityNestedOptionalGet() { return "counted-" + Optional.of(identitySet2()).get(); }
  public static String identityUnmodListAdd() { List<Object> l = new ArrayList<>(); l.add(identitySet2()); return "counted-" + Collections.unmodifiableList(l); }
  public static String identityHashMapOfKeys() { Tag a = new Tag(1), b = new Tag(2); return "counted-" + Map.of(identitySetOf(a), "x", identitySetOf(b), "y").get(Set.of(a)); }
  public static String identityHashSetOfTwo() { Tag a = new Tag(1), b = new Tag(2); return "counted-" + Set.of(identitySetOf(a), identitySetOf(b)).contains(Set.of(a)); }
  public static String identityHashArrays() { return "counted-" + Arrays.hashCode(new Object[] { identitySetOf(new Tag(1)) }); }
  public static String identityHashDeepArrays() { return "counted-" + Arrays.deepHashCode(new Object[] { identitySetOf(new Tag(1)) }); }
  public static String identityHashMapOfValue() { return "counted-" + Map.of("k", identitySetOf(new Tag(1))).hashCode(); }
  public static String identityHashOptional() { return "counted-" + Optional.of(identitySetOf(new Tag(1))).hashCode(); }
  public static String identityHashEntry() { return "counted-" + Map.entry("k", identitySetOf(new Tag(1))).hashCode(); }
  public static String identityHashRecord() { record Box(Object v) {} return "counted-" + new Box(identitySetOf(new Tag(1))).hashCode(); }
  public static String identityHashSingletonList() { return "counted-" + Collections.singletonList(identitySetOf(new Tag(1))).hashCode(); }
  public static String identityHashArrayList() { return "counted-" + new ArrayList<>(List.of(identitySetOf(new Tag(1)))).hashCode(); }
  public static String identityHashHashSet() { Set<Object> h = new HashSet<>(); h.add(identitySetOf(new Tag(1))); return "counted-" + h.hashCode(); }
  public static String identityHashHashMapValue() { Map<String,Object> h = new HashMap<>(); h.put("k", identitySetOf(new Tag(1))); return "counted-" + h.hashCode(); }
  public static String identityHashSync() { return "counted-" + Collections.synchronizedSet(identitySetOf(new Tag(1))).hashCode(); }
  public static String identityHashEqualsKeyOrder() { Tag a = new Tag(1); Map<Object,String> m = new LinkedHashMap<>(); m.put(identitySetOf(a), "v"); return "counted-" + m.containsKey(Set.of(a)); }
  // Set.of/Map.of tables over an identity set (JDK 25 `SetN`/`MapN`), the
  // review of #738. `K` is equal by `code`, hashed by it, and counts its
  // `hashCode` calls; `idK` is an identity set holding one. Java's answer for
  // the rows below with a number of failures or hits is fixed by the table
  // size (the four or six `code`s visit every starting slot), whatever the
  // identity hash of `k` is; Horizon cannot know it and counts the table.
  static final class K {
    int code; int calls; int eq; K(int code) { this.code = code; }
    @Override public boolean equals(Object o) { eq++; return o instanceof K k && k.code == code; }
    @Override public int hashCode() { calls++; return code; }
    @Override public String toString() { return "K" + code; }
  }
  static Set<K> idK(K k) { Set<K> s = Collections.newSetFromMap(new IdentityHashMap<>()); s.add(k); return s; }
  // A stored key is hashed once, when the table is made; a lookup hashes the argument once.
  public static String immStoredKeyHashOnce() {
    K k = new K(7); Set<K> key = Set.of(k);
    Map<Object,Integer> m = Map.of(key, 1, identitySetOf(new Tag(2)), 2);
    k.calls = 0;
    return m.get(key) + "|" + k.calls;
  }
  public static String immDuplicateMapOf() {
    K k = new K(0); Set<K> s = idK(k); int failures = 0;
    for (int i = 0; i < 4; i++) { k.code = i; try { Map.of(s, 1, Set.of(k), 2); } catch (IllegalArgumentException e) { failures++; } }
    return "" + failures;
  }
  public static String immDuplicateMapOfReversed() {
    K k = new K(0); Set<K> s = idK(k); int failures = 0;
    for (int i = 0; i < 4; i++) { k.code = i; try { Map.of(Set.of(k), 2, s, 1); } catch (IllegalArgumentException e) { failures++; } }
    return "" + failures;
  }
  public static String immDuplicateSetOf() {
    K k = new K(0); Set<K> s = idK(k); int failures = 0;
    for (int i = 0; i < 6; i++) { k.code = i; try { Set.of(s, Set.of(k), "z"); } catch (IllegalArgumentException e) { failures++; } }
    return "" + failures;
  }
  // Java's hit count here depends on the identity hash of `k` (a neighbouring
  // slot can lead the probe to the stored key), so it has no line in java25.txt.
  public static String immLookupHitsUnknownHashes() {
    K k = new K(0); Set<K> s = idK(k); Object o = new Object(); int hits = 0;
    Map<Object,Object> m = Map.of(List.of(s, o), 1, "a", 2);
    for (int i = 0; i < 4; i++) { k.code = i; if (m.get(List.of(Set.of(k), o)) != null) hits++; }
    return "counted-" + hits;
  }
  public static String immLookupContainsUnknownHashes() {
    K k = new K(0); Set<K> s = idK(k); Object o = new Object(); int hits = 0;
    Set<Object> m = Set.of(List.of(s, o), "a", "b");
    for (int i = 0; i < 4; i++) { k.code = i; if (m.contains(List.of(Set.of(k), o))) hits++; }
    return "counted-" + hits;
  }
  // Java calls `equals` only at the slots its probe visits, and `List.hashCode`
  // hashes every element; Horizon cannot place an identity hash, so a table
  // with one is counted, and a key it cannot hash entirely is counted.
  public static String immConstructExtraEquals() {
    K k = new K(7), j = new K(9); Set<K> a = Set.of(k), b = Set.of(j);
    Map.of(identitySetOf(new Tag(2)), 3, a, 1, b, 2);
    return k.calls + "/" + k.eq + "|" + j.calls + "/" + j.eq;
  }
  public static String immLookupExtraEquals() {
    K k = new K(7), j = new K(9); Set<K> a = Set.of(k), b = Set.of(j);
    Map<Object,Integer> m = Map.of(identitySetOf(new Tag(2)), 3, a, 1, b, 2);
    k.calls = 0; k.eq = 0; j.calls = 0; j.eq = 0;
    m.get(b);
    return k.calls + "/" + k.eq + "|" + j.calls + "/" + j.eq;
  }
  public static String immListHashSkippedMapOf() {
    K k = new K(3); Set<K> s = idK(k);
    Map.of(List.of(s, Set.of(k)), 1, "a", 2);
    return "" + k.calls;
  }
  public static String immListHashSkippedSetOf() {
    K k = new K(3); Set<K> s = idK(k);
    Set.of(List.of(s, Set.of(k)), "a", "b");
    return "" + k.calls;
  }
  // A synchronized map wrapper under `newSetFromMap`, and a synchronized view of an identity set.
  public static String syncMapIdentitySet() {
    K k = new K(5); Map<K,Boolean> raw = new IdentityHashMap<>();
    Set<K> t = Collections.newSetFromMap(Collections.synchronizedMap(raw));
    t.add(k); k.calls = 0; int h = t.hashCode();
    return k.calls + "|" + raw.size() + "|" + raw.containsKey(k);
  }
  public static String syncMapHashSet() {
    K k = new K(5); Map<K,Boolean> raw = new HashMap<>();
    Set<K> t = Collections.newSetFromMap(Collections.synchronizedMap(raw));
    t.add(k); k.calls = 0; int h = t.hashCode();
    return k.calls + "|" + raw.size() + "|" + raw.containsKey(k) + "|" + t.getClass().getName();
  }
  public static String syncMapNonEmpty() {
    Map<K,Boolean> raw = new IdentityHashMap<>(); raw.put(new K(1), true);
    try { Collections.newSetFromMap(Collections.synchronizedMap(raw)); return "ok"; } catch (IllegalArgumentException e) { return "IAE|" + e.getMessage(); }
  }
  public static String syncMapNonEmptyHash() {
    Map<K,Boolean> raw = new HashMap<>(); raw.put(new K(1), true);
    try { Collections.newSetFromMap(Collections.synchronizedMap(raw)); return "ok"; } catch (IllegalArgumentException e) { return "IAE|" + e.getMessage(); }
  }
  public static String syncSetOverIdentitySet() { return Collections.synchronizedSet(idK(new K(1))).getClass().getName(); }
  // `contains`/`containsAll` on an IdentityHashMap's own views look up by `==`,
  // also through synchronized and unmodifiable views over them (#752).
  static IdentityHashMap<Tag, Tag> identityOne(Tag key, Tag value) {
    IdentityHashMap<Tag, Tag> m = new IdentityHashMap<>(); m.put(key, value); return m;
  }
  static String lookups(Collection<?> c, Object equal, Object same) {
    return c.contains(equal) + "," + c.contains(same) + "," + c.containsAll(List.of(equal)) + ","
        + c.containsAll(List.of(same)) + "," + c.containsAll(List.of(same, equal)) + "," + c.contains("x");
  }
  public static String identityViewKeys() {
    Tag a = new Tag(1); var m = identityOne(a, new Tag(2)); Set<Tag> k = m.keySet();
    return lookups(k, new Tag(1), a) + "|" + lookups(Collections.synchronizedSet(k), new Tag(1), a)
        + "|" + lookups(Collections.unmodifiableSet(k), new Tag(1), a)
        + "|" + lookups(Collections.unmodifiableSet(Collections.synchronizedSet(k)), new Tag(1), a)
        + "|" + lookups(Collections.synchronizedMap(m).keySet(), new Tag(1), a)
        + "|" + k.contains(null) + "," + k.contains(new Tag(9));
  }
  public static String identityViewValues() {
    Tag b = new Tag(2); var m = identityOne(new Tag(1), b);
    return lookups(m.values(), new Tag(2), b) + "|" + lookups(Collections.unmodifiableMap(m).values(), new Tag(2), b);
  }
  public static String identityViewEntries() {
    Tag a = new Tag(1), b = new Tag(2); var m = identityOne(a, b); var e = m.entrySet();
    Object same = Map.entry(a, b), equal = Map.entry(new Tag(1), new Tag(2));
    return lookups(e, equal, same) + "|" + lookups(Collections.synchronizedSet(e), equal, same)
        + "|" + lookups(Collections.unmodifiableSet(e), equal, same)
        + "|" + e.contains(Map.entry(a, new Tag(2))) + "," + e.contains(Map.entry(new Tag(1), b))
        + "," + e.contains(a);
  }
  public static String identityViewEqualsAndRefused() {
    Tag a = new Tag(1); var m = identityOne(a, new Tag(2));
    Set<Tag> s = Collections.synchronizedSet(m.keySet()), u = Collections.unmodifiableSet(m.keySet());
    String out = s.equals(Set.of(new Tag(1))) + "," + s.equals(Set.of(a)) + "," + u.equals(Set.of(new Tag(1)))
        + "," + u.equals(Set.of(a)) + "," + Set.of(new Tag(1)).equals(s);
    try { u.remove(new Tag(1)); } catch (UnsupportedOperationException x) { out += ",remove"; }
    try { u.add(a); } catch (UnsupportedOperationException x) { out += ",add"; }
    try { u.addAll(List.of()); } catch (UnsupportedOperationException x) { out += ",addAll"; }
    return out + "," + m.size();
  }
  public static String identityViewSyncRemove() {
    var m = identityOne(new Tag(1), new Tag(2));
    return "counted-" + Collections.synchronizedSet(m.keySet()).remove(new Tag(1)) + m.size();
  }
  public static String identityViewSyncAdd() {
    var m = identityOne(new Tag(1), new Tag(2));
    try { Collections.synchronizedSet(m.keySet()).add(new Tag(1)); } catch (UnsupportedOperationException x) { return "counted-refused"; }
    return "counted-added";
  }
  public static String identityViewSyncCollection() {
    var m = identityOne(new Tag(1), new Tag(2));
    return "counted-" + Collections.synchronizedCollection(m.values()).contains(new Tag(2));
  }
  public static String identityViewUnmodifiableCollection() {
    var m = identityOne(new Tag(1), new Tag(2));
    return "counted-" + Collections.unmodifiableCollection(m.keySet()).contains(new Tag(1));
  }
  // A string read back from a list may or may not be the stored key.
  public static String identityViewUnknownString() {
    IdentityHashMap<String, String> m = new IdentityHashMap<>(); m.put("k", "v");
    return "counted-" + Collections.synchronizedSet(m.keySet()).contains(List.of("k").get(0));
  }
  // A `Map.Entry` of the program's own: `entrySet().contains` calls its getters.
  static final class BadEntry implements Map.Entry<Object, Object> {
    public Object getKey() { throw new IllegalStateException("key"); }
    public Object getValue() { throw new IllegalStateException("value"); }
    public Object setValue(Object value) { return value; }
  }
  static final class BadEquals {
    @Override public boolean equals(Object o) { throw new IllegalStateException("equals"); }
    @Override public int hashCode() { return 1; }
  }
  static String answer(java.util.function.Supplier<Object> op) {
    try { return String.valueOf(op.get()); }
    catch (NullPointerException | IllegalStateException e) { return e.getClass().getSimpleName(); }
  }
  // An absent element before the program's entry: it is never asked.
  public static String identityViewForeignElements() {
    Tag a = new Tag(1), b = new Tag(2); var e = identityOne(a, b).entrySet();
    return answer(() -> e.contains(new BadEquals())) + "," + answer(() -> e.contains("x")) + "," + answer(() -> e.contains(null))
        + "," + answer(() -> e.containsAll(List.of("x", new BadEntry())))
        + "," + answer(() -> e.containsAll(List.of(Map.entry(new Tag(1), b), new BadEntry())))
        + "," + answer(() -> e.containsAll(Arrays.asList((Object) null)))
        + "," + answer(() -> e.containsAll(List.of(Map.entry(a, b)))) + "," + answer(() -> e.containsAll(List.of()));
  }
  public static String identityViewContainsAllNull() {
    var m = identityOne(new Tag(1), new Tag(2));
    return answer(() -> m.keySet().containsAll(null)) + "," + answer(() -> m.values().containsAll(null))
        + "," + answer(() -> m.entrySet().containsAll(null))
        + "," + answer(() -> Collections.synchronizedSet(m.keySet()).containsAll(null))
        + "," + answer(() -> Collections.unmodifiableSet(m.entrySet()).containsAll(null));
  }
  static String entryAll(Collection<?> wanted) {
    var e = identityOne(new Tag(1), new Tag(2)).entrySet();
    return "counted-" + answer(() -> e.containsAll(wanted));
  }
  public static String identityViewEntryFirst() {
    return entryAll(List.of(new BadEntry(), Map.entry(new Tag(1), new Tag(2))));
  }
  public static String identityViewEntryThenOther() { return entryAll(List.of(new BadEntry(), "x")); }
  public static String identityViewEntryThenNull() { return entryAll(Arrays.asList(new BadEntry(), null)); }
  // The salted order of a `Set.of` may put the absent element first, or not.
  public static String identityViewEntryInSetOf() {
    return entryAll(Set.of(new BadEntry(), Map.entry(new Tag(1), new Tag(2))));
  }
  public static String identityViewEntryInHashSet() {
    return entryAll(new HashSet<>(Arrays.asList(new BadEntry(), "x")));
  }
  // Lookups through `unmodifiableMap`, and references to them.
  public static String identityUnmodifiableLookups() {
    Tag a = new Tag(1), b = new Tag(2); Map<Tag, Tag> m = Collections.unmodifiableMap(identityOne(a, b));
    return m.get(new Tag(1)) + "," + (m.get(a) == b) + "," + m.containsKey(new Tag(1)) + "," + m.containsKey(a)
        + "," + m.containsValue(new Tag(2)) + "," + m.containsValue(b) + "," + m.getOrDefault(new Tag(1), null);
  }
  static String referenceLookups(Map<Tag, Tag> m, Tag a, Tag b) {
    java.util.function.Function<Object, Tag> get = m::get;
    java.util.function.Predicate<Object> key = m::containsKey, value = m::containsValue,
        inKeys = m.keySet()::contains, inValues = m.values()::contains;
    java.util.function.Predicate<Collection<?>> allKeys = m.keySet()::containsAll;
    return get.apply(new Tag(1)) + "," + (get.apply(a) == b) + "," + key.test(new Tag(1)) + "," + key.test(a)
        + "," + value.test(new Tag(2)) + "," + value.test(b) + "," + inKeys.test(new Tag(1)) + "," + inKeys.test(a)
        + "," + inValues.test(new Tag(2)) + "," + inValues.test(b) + "," + allKeys.test(List.of(new Tag(1)))
        + "," + allKeys.test(List.of(a)) + "," + answer(() -> allKeys.test(null));
  }
  public static String identityReferenceLookups() {
    Tag a = new Tag(1), b = new Tag(2); var m = identityOne(a, b);
    return referenceLookups(m, a, b) + "|" + referenceLookups(Collections.unmodifiableMap(m), a, b)
        + "|" + referenceLookups(Collections.synchronizedMap(m), a, b);
  }
  // A new string is never the stored literal; a reference loses which one it was.
  static IdentityHashMap<String, String> literals() {
    IdentityHashMap<String, String> m = new IdentityHashMap<>(); m.put("k", "v"); return m;
  }
  public static String identityUnmodifiableString() {
    return "" + Collections.unmodifiableMap(literals()).get(new String("k"))
        + Collections.unmodifiableMap(literals()).containsKey(new String("k"));
  }
  public static String identityReferenceString() {
    java.util.function.Function<Object, String> get = literals()::get;
    return "counted-" + get.apply(new String("k"));
  }
  public static String identityReferenceStringKeySet() {
    java.util.function.Predicate<Object> in = literals().keySet()::contains;
    return "counted-" + in.test(new String("k"));
  }
  public static void main(String[] args) {
    System.out.println("basic=" + basic());
    System.out.println("hashMapDifferential=" + hashMapDifferential());
    System.out.println("linkedMapDifferential=" + linkedMapDifferential());
    System.out.println("duplicate=" + duplicate());
    System.out.println("nullMap=" + nullMap());
    System.out.println("chmExact=" + chmExact());
    System.out.println("chmRemoveNull=" + chmRemoveNull());
    System.out.println("chmContainsNull=" + chmContainsNull());
    System.out.println("chmBulk=" + chmBulk());
    System.out.println("identityBasic=" + identityBasic());
    System.out.println("identityStrings=" + identityStrings());
    System.out.println("identityWriteThrough=" + identityWriteThrough());
    System.out.println("identityNulls=" + identityNulls());
    System.out.println("identityNullValue=" + identityNullValue());
    System.out.println("identityNonEmpty=" + identityNonEmpty());
    System.out.println("identityEquals=" + identityEquals());
    System.out.println("identitySyncMembership=" + identitySyncMembership());
    System.out.println("identityEmptyHash=" + identityEmptyHash());
    System.out.println("identityNullHash=" + identityNullHash());
    System.out.println("identityNestedSingle=" + identityNestedSingle());
    System.out.println("identity=" + identity());
    System.out.println("weak=" + weak());
    System.out.println("concurrent=" + concurrent());
    System.out.println("skipList=" + skipList());
    System.out.println("tree=" + tree());
    System.out.println("enumMap=" + enumMap());
    System.out.println("hashtable=" + hashtable());
    System.out.println("immStoredKeyHashOnce=" + immStoredKeyHashOnce());
    System.out.println("immDuplicateMapOf=" + immDuplicateMapOf());
    System.out.println("immDuplicateMapOfReversed=" + immDuplicateMapOfReversed());
    System.out.println("immDuplicateSetOf=" + immDuplicateSetOf());
    System.out.println("syncMapIdentitySet=" + syncMapIdentitySet());
    System.out.println("syncMapHashSet=" + syncMapHashSet());
    System.out.println("syncMapNonEmpty=" + syncMapNonEmpty());
    System.out.println("syncMapNonEmptyHash=" + syncMapNonEmptyHash());
    System.out.println("syncSetOverIdentitySet=" + syncSetOverIdentitySet());
    System.out.println("immConstructExtraEquals=" + immConstructExtraEquals());
    System.out.println("immLookupExtraEquals=" + immLookupExtraEquals());
    System.out.println("immListHashSkippedMapOf=" + immListHashSkippedMapOf());
    System.out.println("immListHashSkippedSetOf=" + immListHashSkippedSetOf());
    System.out.println("identityViewKeys=" + identityViewKeys());
    System.out.println("identityViewValues=" + identityViewValues());
    System.out.println("identityViewEntries=" + identityViewEntries());
    System.out.println("identityViewEqualsAndRefused=" + identityViewEqualsAndRefused());
    System.out.println("identityViewForeignElements=" + identityViewForeignElements());
    System.out.println("identityViewContainsAllNull=" + identityViewContainsAllNull());
    System.out.println("identityUnmodifiableLookups=" + identityUnmodifiableLookups());
    System.out.println("identityReferenceLookups=" + identityReferenceLookups());
    System.out.println("identityUnmodifiableString=" + identityUnmodifiableString());
  }
}
