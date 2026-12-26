package demo;

import java.util.*;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.function.*;
import java.util.stream.Stream;

/**
 * Lists built by a copy constructor over a source the model does not know
 * (issue #745). Each public static method is one row.
 */
@SuppressWarnings({"unchecked", "rawtypes"})
public class Probe {
  static Object FIELD;

  static class CopyList extends ArrayList<Object> {
    CopyList(Collection<?> source) { super(source); }
    int ownSize() { return size(); }
  }

  static class OwnSize extends ArrayList<Object> {
    OwnSize(Collection<?> source) { super(source); }
    @Override public int size() { return 42; }
  }

  static Collection<Object> view(Object... elements) {
    return Collections.synchronizedCollection(new ArrayList<>(Arrays.asList(elements)));
  }

  static Map<String, String> checked() {
    return Collections.checkedMap(new HashMap<>(Map.of("k", "v")), String.class, String.class);
  }

  static Set<Object> grownIdentitySet() {
    Set<Object> set = Collections.newSetFromMap(new IdentityHashMap<>());
    for (int i = 0; i < 20; i++) set.add(new Object());
    return set;
  }

  static Map<Object, Object> grownIdentityMap() {
    Map<Object, Object> map = new IdentityHashMap<>();
    for (int i = 0; i < 20; i++) map.put(new Object(), "v");
    return map;
  }

  static Object pass(Object value) { return value; }

  static int count(Collection<?> collection) { return collection.size(); }

  public static String listNotUsed() {
    return "" + (new ArrayList<>(Collections.synchronizedCollection(new ArrayList<>())) != null);
  }

  public static String identityNotUsed() {
    return "" + (new ArrayList<>(Collections.synchronizedCollection(grownIdentitySet())) != null);
  }

  public static String identityAndPassing() {
    List<Object> c = new ArrayList<>(view("b", "a")); FIELD = pass(c); return (c == c) + " " + (FIELD == c) + " " + (c != null) + " " + (FIELD instanceof List) + " " + c.getClass().getName();
  }

  public static String otherListsNotUsed() {
    return (new LinkedList<>(view("a")) != null) + " " + (new Vector<>(view("a")) != null) + " " + (new CopyOnWriteArrayList<>(view("a")) != null) + " " + (new CopyList(view("a")) != null);
  }

  public static String clearedIsEmpty() {
    List<Object> c = new ArrayList<>(view("b", "a")); c.clear(); int n = 0; for (Object o : c) n++; return c.size() + " " + c.isEmpty() + " " + c + " " + n + " " + c.equals(new ArrayList<>()) + " " + new ArrayList<>(c);
  }

  public static String clearedThenWritten() {
    List<Object> c = new ArrayList<>(view("b", "a")); c.add("z"); c.clear(); c.add("x"); c.addAll(List.of("y")); return c.size() + " " + c.get(0) + " " + c;
  }

  public static String clearedThroughView() {
    List<Object> c = new ArrayList<>(view("b", "a")); Collections.synchronizedList(c).clear(); return "" + c.size();
  }

  public static String clearedLinkedList() {
    LinkedList<Object> c = new LinkedList<>(view("a")); c.clear(); c.push("p"); return c.peek() + " " + c.size();
  }

  public static String clearedVector() {
    Vector<Object> c = new Vector<>(view("a")); c.clear(); return c.size() + " " + c;
  }

  public static String appendedThenCleared() {
    LinkedList<Object> c = new LinkedList<>(view("a")); c.push("p"); c.addFirst("f"); c.addLast("l"); c.offer("o"); c.offerLast("h"); boolean added = c.add("q"); c.clear(); c.add("r"); return added + " " + c.size() + " " + c;
  }

  public static String clearedCopyOnWrite() {
    List<Object> c = new CopyOnWriteArrayList<>(view("a")); c.clear(); return c.size() + " " + c;
  }

  public static String clearedSubclass() {
    CopyList c = new CopyList(view("a")); c.clear(); c.add("q"); return c.ownSize() + " " + c.get(0);
  }

  public static String overridingSubclass() {
    return "" + new OwnSize(view("a")).size();
  }

  public static String listSize() {
    return "" + new ArrayList<>(Collections.synchronizedCollection(new ArrayList<>())).size();
  }

  public static String listGet() {
    List<Object> c = new ArrayList<>(Collections.synchronizedCollection(new ArrayList<Object>(List.of("a")))); return "" + c.get(0);
  }

  public static String hashSetSource() {
    Set<Object> set = new HashSet<>(); for (int i = 0; i < 20; i++) set.add(new Object()); return "" + new ArrayList<>(Collections.synchronizedCollection(set)).size();
  }

  public static String checkedSize() {
    return "" + new ArrayList<>(Collections.checkedCollection(new ArrayList<String>(), String.class)).size();
  }

  public static String identityKeySet() {
    return "" + new ArrayList<>(grownIdentityMap().keySet()).size();
  }

  public static String identityValues() {
    return "" + new ArrayList<>(grownIdentityMap().values()).size();
  }

  public static String identitySyncSize() {
    return "" + new ArrayList<>(Collections.synchronizedCollection(grownIdentitySet())).size();
  }

  public static String identitySyncToArray() {
    return "" + Collections.synchronizedCollection(grownIdentitySet()).toArray().length;
  }

  public static String identitySyncAddAll() {
    List<Object> c = new ArrayList<>(); c.addAll(Collections.synchronizedCollection(grownIdentitySet())); return "" + c.size();
  }

  public static String linkedSize() {
    return "" + new LinkedList<>(view("a")).size();
  }

  public static String linkedPeek() {
    return "" + new LinkedList<>(view("a")).peek();
  }

  public static String vectorElement() {
    return "" + new Vector<>(view("a")).elementAt(0);
  }

  public static String vectorCapacity() {
    return "" + new Vector<>(view("a", "b")).capacity();
  }

  public static String copyOnWriteSize() {
    return "" + new CopyOnWriteArrayList<>(view("a")).size();
  }

  public static String subclassSize() {
    return "" + new CopyList(view("a")).size();
  }

  public static String subclassOwnRead() {
    return "" + new CopyList(view("a")).ownSize();
  }

  public static String isEmpty() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + c.isEmpty();
  }

  public static String forEachLoop() {
    List<Object> c = new ArrayList<>(view("b", "a")); String s = ""; for (Object o : c) s += o; return s;
  }

  public static String forEachCall() {
    List<Object> c = new ArrayList<>(view("b", "a")); StringBuilder s = new StringBuilder(); c.forEach(s::append); return s.toString();
  }

  public static String stream() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + c.stream().count();
  }

  public static String contains() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + c.contains("a");
  }

  public static String toStringOf() {
    List<Object> c = new ArrayList<>(view("b", "a")); return c.toString();
  }

  public static String hashCodeOf() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + c.hashCode();
  }

  public static String equalsOf() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + c.equals(new ArrayList<>());
  }

  public static String removeElement() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + c.remove("a");
  }

  public static String setAt() {
    List<Object> c = new ArrayList<>(view("b", "a")); c.set(0, "z"); return "" + c.get(0);
  }

  public static String addAt() {
    List<Object> c = new ArrayList<>(view("b", "a")); c.add(0, "z"); return "" + c.get(0);
  }

  public static String subList() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + c.subList(0, 1).size();
  }

  public static String catchesIndex() {
    List<Object> c = new ArrayList<>(view("b", "a")); try { c.get(0); return "element"; } catch (IndexOutOfBoundsException e) { return "empty"; }
  }

  public static String addThenSize() {
    List<Object> c = new ArrayList<>(view("b", "a")); c.add("z"); return "" + c.size();
  }

  public static String addThenGet() {
    List<Object> c = new ArrayList<>(view("b", "a")); c.add("z"); return "" + c.get(0);
  }

  public static String viewOfCopy() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + Collections.synchronizedList(c).size();
  }

  public static String readByJarCode() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + count(c);
  }

  public static String hashSetCopy() {
    return "" + new HashSet<>(view("a")).size();
  }

  public static String treeSetCopy() {
    return "" + new TreeSet<>(view("a")).size();
  }

  public static String arrayDequeCopy() {
    return "" + new ArrayDeque<>(view("a")).size();
  }

  public static String priorityQueueCopy() {
    return "" + new PriorityQueue<>(view("a")).size();
  }

  public static String hashMapCopy() {
    return "" + new HashMap<>(checked()).size();
  }

  public static String treeMapCopy() {
    return "" + new TreeMap<>(checked()).size();
  }

  public static String addAllInto() {
    List<Object> c = new ArrayList<>(List.of("q")); c.addAll(view("a")); return "" + c.size();
  }

  public static String putAllInto() {
    Map<String, String> c = new HashMap<>(); c.putAll(checked()); return "" + c.size();
  }

  public static String copyOfCopy() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + new ArrayList<>(c).size();
  }

  public static String addCopyTo() {
    List<Object> c = new ArrayList<>(view("b", "a")); List<Object> d = new ArrayList<>(); d.addAll(c); return "" + d.size();
  }

  public static String setOfCopy() {
    List<Object> c = new ArrayList<>(view("b", "a")); return "" + new HashSet<>(c).size();
  }

  enum Kind { ONE }

  static List<Object> copy() { return new ArrayList<>(view("b", "a")); }

  interface Mutation { void run(); }

  static String thrown(Mutation mutation) {
    try { mutation.run(); return "done"; } catch (UnsupportedOperationException e) { return "UOE"; }
  }

  static String listMutators(List<Object> u) {
    return thrown(() -> u.add("x")) + thrown(() -> u.add(0, "x")) + thrown(() -> u.set(0, "x")) + thrown(() -> u.clear()) + thrown(() -> u.remove("a")) + thrown(() -> u.remove(0)) + thrown(() -> u.addAll(List.of("x"))) + thrown(() -> u.addAll(0, List.of())) + thrown(() -> u.addAll(copy())) + thrown(() -> u.removeAll(List.of())) + thrown(() -> u.retainAll(List.of())) + thrown(() -> u.removeIf(e -> false)) + thrown(() -> u.replaceAll(e -> e)) + thrown(() -> u.sort(null)) + thrown(() -> u.addFirst("x")) + thrown(() -> u.addLast("x"));
  }

  public static String unmodifiableListMutators() {
    return listMutators(Collections.unmodifiableList(copy()));
  }

  public static String unmodifiableMapMutators() {
    Map<Object, Object> u = Collections.unmodifiableMap(grownIdentityMap()); return thrown(() -> u.put("k", "v")) + thrown(() -> u.remove("k")) + thrown(() -> u.clear()) + thrown(() -> u.putIfAbsent("k", "v")) + thrown(() -> u.merge("k", "v", (a, b) -> b));
  }

  public static String unmodifiableKnownMutators() {
    return listMutators(Collections.unmodifiableList(new ArrayList<>(List.of("b", "a"))));
  }

  static String search(Collection<Object> o) {
    List<Object> c = copy(); o.add("s"); o.add(7); o.add(Kind.ONE); o.add(c); o.add("t");
    String found = o.contains(c) + " ";
    if (o instanceof List<Object> l) found += l.indexOf(c) + " " + l.lastIndexOf(c) + " ";
    return found + o.remove(c) + " " + o.size() + " " + o.contains(c);
  }

  public static String searchArrayList() { return search(new ArrayList<>()); }

  public static String searchLinkedList() { return search(new LinkedList<>()); }

  public static String searchVector() { return search(new Vector<>()); }

  public static String searchCopyOnWrite() { return search(new CopyOnWriteArrayList<>()); }

  public static String searchArrayDeque() { return search(new ArrayDeque<>()); }

  public static String searchImmutable() {
    List<Object> c = copy(); List<Object> o = List.of("s", c, "t"); return o.contains(c) + " " + o.indexOf(c) + " " + o.lastIndexOf(c);
  }

  public static String searchPastNull() {
    List<Object> c = copy(); List<Object> o = new ArrayList<>(); o.add(null); o.add(c); o.add(null); return o.contains(c) + " " + o.indexOf(c) + " " + o.lastIndexOf(c) + " " + o.remove(c) + " " + o.size();
  }

  public static String searchKnownList() {
    List<Object> c = new ArrayList<>(List.of("b", "a")); List<Object> o = new ArrayList<>(); o.add("s"); o.add(c); return o.contains(c) + " " + o.indexOf(c) + " " + o.remove(c) + " " + o.size();
  }

  public static String searchPastList() {
    List<Object> c = copy(); List<Object> o = new ArrayList<>(); o.add(new ArrayList<>()); o.add(c); return "" + o.indexOf(c);
  }

  public static String equalsItself() {
    List<Object> c = copy(); BiPredicate<Object, Object> same = Object::equals; Predicate<Object> bound = c::equals; return c.equals(c) + " " + same.test(c, c) + " " + bound.test(c);
  }

  public static String refSize() {
    IntSupplier size = copy()::size; return "" + size.getAsInt();
  }

  public static String refContains() {
    Predicate<Object> contains = copy()::contains; return "" + contains.test("a");
  }

  public static String refToString() {
    Supplier<String> text = copy()::toString; return text.get();
  }

  public static String refForEach() {
    Consumer<Consumer<Object>> each = copy()::forEach; StringBuilder s = new StringBuilder(); each.accept(s::append); return s.toString();
  }

  public static String unboundRefSize() {
    return "" + Stream.of(copy()).mapToInt(Collection::size).sum();
  }

  public static String unmodifiableViewSize() {
    return "" + Collections.unmodifiableList(copy()).size();
  }

  public static String refOverridingSize() {
    IntSupplier size = new OwnSize(view("a"))::size; return "" + size.getAsInt();
  }

  public static String refClearThenSize() {
    List<Object> c = copy(); Runnable clear = c::clear; clear.run(); IntSupplier size = c::size; return "" + size.getAsInt();
  }

  public static String refKnownList() {
    List<Object> c = new ArrayList<>(List.of("b", "a")); IntSupplier size = c::size; Predicate<Object> contains = c::contains; return size.getAsInt() + " " + contains.test("a") + " " + Collections.unmodifiableList(c).size() + " " + c.equals(c);
  }

  public static String linkedCopyOfCopy() {
    return "" + new LinkedList<>(copy()).size();
  }

  public static String vectorCopyOfCopy() {
    return "" + new Vector<>(copy()).size();
  }

  public static String copyOnWriteCopyOfCopy() {
    return "" + new CopyOnWriteArrayList<>(copy()).size();
  }

  public static String copyOfCopyCleared() {
    List<Object> c = new ArrayList<>(copy()); c.clear(); return "" + (c != null);
  }

  record Holder(List<Object> list) {}

  public static String storedByReference() {
    List<Object> c = copy(); List<Object> asList = Arrays.asList(c); Map<String, Object> of = Map.of("k", c); Map.Entry<String, Object> entry = Map.entry("k", c); Holder holder = new Holder(c); return (asList.get(0) == c) + " " + (of.get("k") == c) + " " + (entry.getValue() == c) + " " + (holder.list() == c) + " " + (Optional.of(c).get() == c);
  }

  public static String comparedByIdentity() {
    List<Object> c = copy(); return c.equals(null) + " " + c.equals("x") + " " + Objects.equals(c, c) + " " + Optional.of(c).equals(Optional.of(c)) + " " + new Holder(c).equals(new Holder(c)) + " " + Map.entry("k", c).equals(Map.entry("k", c));
  }

  public static String answersWithoutContents() {
    List<Object> c = copy(); boolean added = c.add("z"); c.add(0, "y"); c.addFirst("f"); c.addLast("l"); return added + " " + c.addAll(List.of("p")) + " " + c.addAll(List.of()) + " " + Collections.addAll(c, "r") + " " + c.containsAll(List.of()) + " " + c.removeAll(List.of()) + " " + new CopyOnWriteArrayList<>(view("a")).add("x") + " " + new Vector<>(view("a")).addAll(List.of());
  }

  public static String addAllThroughView() {
    List<Object> u = Collections.unmodifiableList(copy()); return thrown(() -> Collections.addAll(u, "r"));
  }

  public static String searchPastValues() {
    List<Object> c = copy(); List<Object> o = new ArrayList<>(Arrays.asList("s", null, c)); Set<Object> values = new HashSet<>(List.of("x")); return o.contains(c) + " " + o.indexOf("t") + " " + Collections.singletonList(c).contains(c) + " " + values.contains("x");
  }

  public static String otherListCompared() {
    List<Object> c = copy(); List<Object> o = new ArrayList<>(); o.add(c); return "" + o.contains(List.of("b", "a"));
  }

  public static String containerText() {
    List<Object> o = new ArrayList<>(); o.add(copy()); return o.toString();
  }

  static final String[] NAMES = {
    "listNotUsed",
    "identityNotUsed",
    "identityAndPassing",
    "otherListsNotUsed",
    "clearedIsEmpty",
    "clearedThenWritten",
    "clearedThroughView",
    "clearedLinkedList",
    "clearedVector",
    "appendedThenCleared",
    "clearedCopyOnWrite",
    "clearedSubclass",
    "overridingSubclass",
    "listSize",
    "listGet",
    "hashSetSource",
    "checkedSize",
    "identityKeySet",
    "identityValues",
    "identitySyncSize",
    "identitySyncToArray",
    "identitySyncAddAll",
    "linkedSize",
    "linkedPeek",
    "vectorElement",
    "vectorCapacity",
    "copyOnWriteSize",
    "subclassSize",
    "subclassOwnRead",
    "isEmpty",
    "forEachLoop",
    "forEachCall",
    "stream",
    "contains",
    "toStringOf",
    "hashCodeOf",
    "equalsOf",
    "removeElement",
    "setAt",
    "addAt",
    "subList",
    "catchesIndex",
    "addThenSize",
    "addThenGet",
    "viewOfCopy",
    "readByJarCode",
    "hashSetCopy",
    "treeSetCopy",
    "arrayDequeCopy",
    "priorityQueueCopy",
    "hashMapCopy",
    "treeMapCopy",
    "addAllInto",
    "putAllInto",
    "copyOfCopy",
    "addCopyTo",
    "setOfCopy",
    "unmodifiableListMutators",
    "unmodifiableMapMutators",
    "unmodifiableKnownMutators",
    "searchArrayList",
    "searchLinkedList",
    "searchVector",
    "searchCopyOnWrite",
    "searchArrayDeque",
    "searchImmutable",
    "searchPastNull",
    "searchKnownList",
    "searchPastList",
    "equalsItself",
    "refSize",
    "refContains",
    "refToString",
    "refForEach",
    "unboundRefSize",
    "unmodifiableViewSize",
    "refOverridingSize",
    "refClearThenSize",
    "refKnownList",
    "linkedCopyOfCopy",
    "vectorCopyOfCopy",
    "copyOnWriteCopyOfCopy",
    "copyOfCopyCleared",
    "storedByReference",
    "comparedByIdentity",
    "answersWithoutContents",
    "addAllThroughView",
    "searchPastValues",
    "otherListCompared",
    "containerText"
  };

  public static void main(String[] args) throws Exception {
    for (String name : NAMES) {
      System.out.println(name + "=" + Probe.class.getMethod(name).invoke(null));
    }
  }
}
