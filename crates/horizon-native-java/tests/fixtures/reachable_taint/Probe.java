package demo;

import java.util.*;
import java.lang.reflect.Method;
import lib.Mutator;

public final class Probe {
    public static class Base { public Object values; }
    public static final class Holder extends Base {
        Holder(Object values) { this.values = values; }
    }
    public static final class ForeignHolder extends Mutator.Box {
        public Object values;
        ForeignHolder(Object values) { this.values = values; }
    }
    private static ArrayList<String> list() {
        ArrayList<String> values = new ArrayList<>();
        values.add("x");
        return values;
    }
    public static String arrayReach() {
        ArrayList<String> target = list();
        Mutator.touch(new Object[] {target});
        return "" + target.size();
    }
    public static String reflectiveArrayReach() throws ReflectiveOperationException {
        ArrayList<String> target = list();
        Method method = Collections.class.getDeclaredMethod("fill", List.class, Object.class);
        method.invoke(null, target, "changed");
        return target.get(0);
    }
    public static String nestedCollectionReach() {
        ArrayList<String> target = list();
        ArrayList<Object> container = new ArrayList<>();
        container.add(target);
        Mutator.touch(container);
        return "" + target.size();
    }
    public static String jarFieldReach() {
        ArrayList<String> target = list();
        Mutator.touch(new Holder(target));
        return "" + target.size();
    }
    public static String receiverFieldReach() {
        ArrayList<String> target = list();
        ForeignHolder holder = new ForeignHolder(target);
        holder.touch();
        return "" + target.size();
    }
    public static String opaqueGetReach() {
        ArrayList<String> target = list();
        com.google.common.collect.OpaqueCollection.get(new Holder(target));
        return "" + target.size();
    }
    public static String builderAppendReach() {
        ArrayList<String> target = list();
        Mutator.touch(new Object[] {target});
        StringBuilder text = new StringBuilder();
        if (text.append(target).append('|') != text) throw new AssertionError("builder identity");
        return text.toString();
    }
    public static String bufferAppendReach() {
        ArrayList<String> target = list();
        Mutator.touch(new Object[] {target});
        StringBuffer text = new StringBuffer();
        if (text.append(target).append('|') != text) throw new AssertionError("buffer identity");
        return text.toString();
    }
    public static String lambdaCaptureReach() {
        ArrayList<String> target = list();
        Mutator.run(() -> target.add("changed"));
        return "" + target.size();
    }
    public static String methodReferenceReach() {
        ArrayList<String> target = list();
        Mutator.run(target::clear);
        return "" + target.size();
    }
    public static String iteratorCaptureReach() {
        ArrayList<String> target = list();
        Iterator<String> iterator = target.iterator();
        iterator.next();
        Mutator.run(iterator::remove);
        return "" + target.size();
    }
    public static String iteratorAfterReach() {
        ArrayList<String> target = list();
        Mutator.touch(new Holder(target));
        Iterator<String> iterator = target.iterator();
        return "" + iterator.hasNext();
    }
    public static String directMethodReferenceReach() {
        ArrayList<String> target = list();
        java.util.function.Consumer<Object> callback = Mutator::touch;
        callback.accept(new Holder(target));
        return "" + target.size();
    }
    public static String inheritedMethodReferenceReach() {
        ArrayList<String> target = list();
        ForeignHolder holder = new ForeignHolder(target);
        Runnable callback = holder::touch;
        callback.run();
        return "" + target.size();
    }
    public static String mapKeyReach() {
        ArrayList<String> target = list();
        HashMap<Object, Object> container = new HashMap<>();
        container.put(target, "value");
        Mutator.touch(container);
        return "" + target.size();
    }
    public static String mapValueReach() {
        ArrayList<String> target = list();
        HashMap<Object, Object> container = new HashMap<>();
        container.put("key", target);
        Mutator.touch(container);
        return "" + target.size();
    }
    public static String immutableContainerReach() {
        ArrayList<String> target = list();
        Mutator.touch(List.of(target));
        return "" + target.size();
    }
    public static String optionalReach() {
        ArrayList<String> target = list();
        Mutator.touch(Optional.of(target));
        return "" + target.size();
    }
    public static String cycleReach() {
        ArrayList<String> target = list();
        Object[] cycle = new Object[2];
        cycle[0] = cycle;
        cycle[1] = target;
        Mutator.touch(cycle);
        return "" + target.size();
    }
    public static String deepReach() {
        ArrayList<String> target = list();
        Object root = target;
        for (int i = 0; i < 100; ++i) root = new Holder(root);
        Mutator.touch(root);
        return "" + target.size();
    }
    public static String repeatedViewReach() {
        ArrayList<String> target = list();
        HashSet<String> unrelated = new HashSet<>();
        unrelated.add("safe");
        Mutator.touch(Collections.unmodifiableList(Collections.nCopies(1000000, target)));
        return target.size() + ":" + unrelated.size();
    }
    public static String primitiveArrayLeaf() {
        ArrayList<String> target = list();
        Mutator.touch(Mutator.bytes());
        return "" + target.size();
    }
    public static String boundedReach() {
        ArrayList<String> target = list();
        HashSet<String> unrelated = new HashSet<>();
        unrelated.add("safe");
        Object[] root = new Object[4200];
        root[0] = target;
        Mutator.touch(root);
        return target.size() + ":" + unrelated.size();
    }
    public static String unreachableCollection() {
        ArrayList<String> target = list();
        Mutator.touch(new Holder("unrelated"));
        return "" + target.size();
    }
    public static String unrelatedBesideReachable() {
        ArrayList<String> target = list();
        HashSet<String> unrelated = new HashSet<>();
        unrelated.add("safe");
        Mutator.touch(new Holder(target));
        return target.size() + ":" + unrelated.size();
    }
    public static String pureCountedCall() {
        ArrayList<String> target = list();
        System.identityHashCode(new Object[] {target});
        return "" + target.size();
    }
    public static String immutableContents() {
        List<String> target = List.of("safe");
        // A counted library call receives the immutable collection but cannot
        // mutate its own contents; no mutable child is reachable.
        Mutator.run(() -> target.size());
        return "" + target.size();
    }
    // #603 review: #705 refuses a dereference of a counted `append` result,
    // so the rows above stop before `toString`. These never use `append`'s
    // result: the builder's own later reads must count once the tainted list
    // is appended.
    public static String builderNoChain() {
        ArrayList<String> target = list();
        Mutator.touch(new Object[] {target});
        StringBuilder text = new StringBuilder();
        text.append(target);
        text.append('|');
        return text.toString();
    }
    public static String bufferNoChain() {
        ArrayList<String> target = list();
        Mutator.touch(new Object[] {target});
        StringBuffer text = new StringBuffer();
        text.append(target);
        text.append('|');
        return text.toString();
    }
    public static String builderSizeOnly() {
        ArrayList<String> target = list();
        Mutator.touch(new Object[] {target});
        StringBuilder text = new StringBuilder();
        text.append(target);
        return "" + text.length();
    }
    public static void main(String[] args) throws Exception {
        for (String name : args) System.out.println(name + "=" +
            Probe.class.getMethod(name).invoke(null));
    }
}
