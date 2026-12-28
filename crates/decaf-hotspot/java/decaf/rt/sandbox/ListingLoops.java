package decaf.rt.sandbox;

import decaf.rt.Bridge;
import java.io.File;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.constantpool.MethodRefEntry;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.DiscontinuedInstruction;
import java.lang.classfile.instruction.ExceptionCatch;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.ref.WeakReference;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.BitSet;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;

/**
 * A folder listing whose order the method that asked for it cannot see (docs/hotspot/sandbox.md,
 * "Directory listings").
 *
 * <p>The model holds a folder's entries but not the order {@code readdir} gives them in, so it
 * counts a listing of two or more. {@code for (File f : dir.listFiles()) if (!f.isDirectory())
 * ...} does the same thing in every order when all the entries are folders. {@link #plan} proves
 * that shape on the method as woven: from the call on, the array stays in local variables, and
 * each read of one is its length, a null check, or an element that goes straight into
 * {@code File.isDirectory()} and a branch, and is not read again on the branch a folder takes.
 * Nothing else may touch the array or an element, so a returned, stored, passed or sorted array
 * is never planned.
 *
 * <p>At such a call {@link #listFiles} asks the model for the entries if every one is a known
 * folder; any other answer leaves the call as it was. {@link #entry} refuses if an entry of an
 * array handed out this way ever takes the other branch.
 */
public final class ListingLoops {
    private static final ClassDesc SELF = ClassDesc.of("decaf.rt.sandbox.ListingLoops");
    private static final ClassDesc FILES = ClassDesc.of("java.io.File").arrayType();
    private static final String FILE = "java/io/File", LIST = "()[Ljava/io/File;";
    private static final String KEY = FILE + "#listFiles" + LIST;

    /** {@code calls}: the offsets of the listings; {@code tests}: the branch after each
     * {@code isDirectory}, with the local variable that holds the array there. */
    public record Plan(Set<Integer> calls, Map<Integer, Integer> tests) {}

    private static final List<WeakReference<File[]>> UNORDERED = new ArrayList<>();

    private ListingLoops() {}

    /** Whether any method of the class can hold such a call. */
    public static boolean candidate(ClassModel owner) {
        for (var entry : owner.constantPool()) {
            if (entry instanceof MethodRefEntry m && m.name().equalsString("listFiles")
                    && m.type().equalsString(LIST) && m.owner().asInternalName().equals(FILE)) return true;
        }
        return false;
    }

    /** The planned sites of {@code method}, or null when there are none. */
    public static Plan plan(MethodModel method) {
        if (!(method.code().orElse(null) instanceof CodeAttribute code)) return null;
        var ins = new ArrayList<Instruction>();
        var at = new HashMap<Integer, Integer>();
        var offsets = new ArrayList<Integer>();
        int bci = 0;
        for (var element : code) {
            if (!(element instanceof Instruction i)) continue;
            // A switch's padding depends on its offset, which this does not track.
            if (i instanceof DiscontinuedInstruction || i instanceof TableSwitchInstruction
                    || i instanceof LookupSwitchInstruction) return null;
            at.put(bci, ins.size());
            offsets.add(bci);
            ins.add(i);
            bci += i.sizeInBytes();
        }
        if (bci != code.codeLength()) return null;
        var flow = new Flow(code, ins, at, offsets);
        var calls = new TreeSet<Integer>();
        var tests = new HashMap<Integer, Integer>();
        for (int i = 0; i + 1 < ins.size(); i++) {
            if (!call(ins.get(i), "listFiles", LIST)) continue;
            Map<Integer, Integer> found = flow.follow(i);
            if (found == null) continue;
            calls.add(offsets.get(i));
            tests.putAll(found);
        }
        return calls.isEmpty() ? null : new Plan(calls, tests);
    }

    private static boolean call(Instruction ins, String name, String type) {
        return ins instanceof InvokeInstruction i && i.opcode() == Opcode.INVOKEVIRTUAL
                && i.owner().asInternalName().equals(FILE) && i.name().equalsString(name)
                && i.type().equalsString(type);
    }

    /** The locals that may hold the array, and those that may hold one of its elements. */
    private record State(BitSet arrays, BitSet elements) {
        State copy() { return new State((BitSet) arrays.clone(), (BitSet) elements.clone()); }

        boolean merge(State other) {
            int before = arrays.cardinality() + elements.cardinality();
            arrays.or(other.arrays);
            elements.or(other.elements);
            return arrays.cardinality() + elements.cardinality() != before;
        }

        void clear(int slot) {
            arrays.clear(slot);
            elements.clear(slot);
        }
    }

    private record Flow(CodeAttribute code, List<Instruction> ins, Map<Integer, Integer> at, List<Integer> offsets) {
        int index(Label label) { return at.getOrDefault(code.labelToBci(label), -1); }

        private Instruction ins(int i) { return i < ins.size() ? ins.get(i) : null; }

        /** Whether anything but the instruction before it can lead to {@code from + 1 .. to}. */
        private boolean entered(int from, int to) {
            for (int i = 0; i < ins.size(); i++) {
                if (ins.get(i) instanceof BranchInstruction b) {
                    int target = index(b.target());
                    if (target > from && target <= to) return true;
                }
            }
            for (ExceptionCatch handler : code.exceptionHandlers()) {
                int target = index(handler.handler());
                if (target > from && target <= to) return true;
            }
            return false;
        }

        /** The tests of the array the call at {@code start} answers, or null: order can show. */
        Map<Integer, Integer> follow(int start) {
            if (!(ins(start + 1) instanceof StoreInstruction store) || store.typeKind() != TypeKind.REFERENCE
                    || entered(start, start + 1)) return null;
            var tests = new HashMap<Integer, Integer>();
            var states = new State[ins.size()];
            var work = new ArrayDeque<Integer>();
            var first = new State(new BitSet(), new BitSet());
            first.arrays.set(store.slot());
            if (!flow(states, work, start + 2, first)) return null;
            while (!work.isEmpty()) {
                int i = work.poll();
                State state = states[i];
                // An exception can leave with the locals as they are here.
                int offset = offsets.get(i);
                for (ExceptionCatch handler : code.exceptionHandlers()) {
                    if (code.labelToBci(handler.tryStart()) <= offset && offset < code.labelToBci(handler.tryEnd())
                            && !flow(states, work, index(handler.handler()), state)) return null;
                }
                Instruction in = ins.get(i);
                if (in instanceof LoadInstruction load && load.typeKind() == TypeKind.REFERENCE) {
                    if (state.elements.get(load.slot())) return null;
                    if (state.arrays.get(load.slot())) {
                        Instruction next = ins(i + 1);
                        if (next == null || entered(i, i + 1)) return null;
                        if (next.opcode() == Opcode.ARRAYLENGTH) {
                            if (!flow(states, work, i + 2, state)) return null;
                            continue;
                        }
                        // The array is not null: only that way on.
                        if (next instanceof BranchInstruction b && (b.opcode() == Opcode.IFNULL || b.opcode() == Opcode.IFNONNULL)) {
                            if (!flow(states, work, b.opcode() == Opcode.IFNULL ? i + 2 : index(b.target()), state)) return null;
                            continue;
                        }
                        // A second name for the array.
                        if (next instanceof StoreInstruction copy) {
                            State after = state.copy();
                            after.clear(copy.slot());
                            after.arrays.set(copy.slot());
                            if (!flow(states, work, i + 2, after)) return null;
                            continue;
                        }
                        // aload array, iload index, aaload, astore element, aload element,
                        // File.isDirectory, ifne|ifeq
                        if (!(next instanceof LoadInstruction number) || number.typeKind() != TypeKind.INT
                                || !(ins(i + 2) instanceof Instruction read) || read.opcode() != Opcode.AALOAD
                                || !(ins(i + 3) instanceof StoreInstruction element) || element.slot() == load.slot()
                                || !(ins(i + 4) instanceof LoadInstruction use) || use.slot() != element.slot()
                                || !(ins(i + 5) instanceof Instruction test) || !call(test, "isDirectory", "()Z")
                                || !(ins(i + 6) instanceof BranchInstruction branch)
                                || branch.opcode() != Opcode.IFNE && branch.opcode() != Opcode.IFEQ
                                || entered(i, i + 6)) return null;
                        State after = state.copy();
                        after.clear(element.slot());
                        after.elements.set(element.slot());
                        // Inside the sequence an exception leaves with the element stored.
                        for (int k = i + 1; k <= i + 6; k++) {
                            int inside = offsets.get(k);
                            for (ExceptionCatch handler : code.exceptionHandlers()) {
                                if (code.labelToBci(handler.tryStart()) <= inside && inside < code.labelToBci(handler.tryEnd())
                                        && !(flow(states, work, index(handler.handler()), state)
                                                && flow(states, work, index(handler.handler()), after))) return null;
                            }
                        }
                        // Every entry is a folder: only that way on (`entry` holds it to that).
                        tests.put(offsets.get(i + 6), load.slot());
                        if (!flow(states, work, branch.opcode() == Opcode.IFNE ? index(branch.target()) : i + 7, after)) return null;
                        continue;
                    }
                }
                State after = state;
                if (in instanceof StoreInstruction s) {
                    after = state.copy();
                    after.clear(s.slot());
                    if (s.typeKind().slotSize() == 2) after.clear(s.slot() + 1);
                }
                if (in instanceof BranchInstruction b) {
                    if (!flow(states, work, index(b.target()), after)) return null;
                    if (b.opcode() == Opcode.GOTO || b.opcode() == Opcode.GOTO_W) continue;
                } else if (in.opcode() == Opcode.ATHROW || in.opcode().kind() == Opcode.Kind.RETURN) {
                    continue;
                }
                if (!flow(states, work, i + 1, after)) return null;
            }
            return tests;
        }

        private boolean flow(State[] states, ArrayDeque<Integer> work, int to, State state) {
            if (to < 0 || to >= ins.size()) return false;
            if (states[to] == null) states[to] = state.copy();
            else if (!states[to].merge(state)) return true;
            work.add(to);
            return true;
        }
    }

    /** A planned listing: the model's folders, or the call as {@code written}. */
    public static void emitListing(CodeBuilder code, Runnable written) {
        var asWritten = code.newLabel();
        var done = code.newLabel();
        code.dup().invokestatic(SELF, "listFiles", MethodTypeDesc.of(FILES, ClassDesc.of("java.io.File")))
                .dup().ifnull(asWritten).swap().pop().goto_(done).labelBinding(asWritten).pop();
        written.run();
        code.labelBinding(done);
    }

    /** Before a planned test's branch, with the test's answer on the stack. */
    public static void emitTest(CodeBuilder code, int array) {
        code.dup().aload(array).invokestatic(SELF, "entry", MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_boolean, FILES));
    }

    /** The entries of {@code file} when it holds two or more and all are known folders. */
    public static File[] listFiles(File file) {
        if (file == null || file.getClass() != File.class) return null;
        File[] files = Models.folders(file);
        if (files != null) {
            synchronized (UNORDERED) {
                UNORDERED.removeIf(known -> known.get() == null);
                UNORDERED.add(new WeakReference<>(files));
            }
        }
        return files;
    }

    /** Refuse once an entry whose place in the order was made up is not skipped as a folder. */
    public static void entry(boolean folder, File[] files) {
        if (folder) return;
        synchronized (UNORDERED) {
            for (var known : UNORDERED) {
                if (known.get() == files) throw Bridge.refuse(KEY + ": the order of the entries is not known");
            }
        }
    }
}
