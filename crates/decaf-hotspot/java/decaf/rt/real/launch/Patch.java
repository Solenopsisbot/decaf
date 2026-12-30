package decaf.rt.real.launch;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassModel;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeModel;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.Instruction;
import java.lang.classfile.Label;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ExceptionCatch;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.LabelTarget;
import java.lang.classfile.instruction.LoadInstruction;
import java.lang.classfile.instruction.LocalVariable;
import java.lang.classfile.instruction.LocalVariableType;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.classfile.instruction.StoreInstruction;
import java.lang.classfile.instruction.SwitchCase;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.classfile.instruction.ThrowInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeSet;

/**
 * The two methods the launch changes as their classes are defined: Fabric Loader's
 * {@code invokeEntrypoints}, which gets a record of its steps, and the game's {@code main}, which
 * gets an end. Rust calls this from the JVM's class file hook and refuses the launch when it
 * throws. The loader jar and the game jar are pinned by SHA-256 ({@code src/real/mod.rs}); a shape
 * this class does not know still throws.
 */
public final class Patch {
    private Patch() {}

    private static final String HOOKS = "net/fabricmc/loader/impl/game/minecraft/Hooks";
    private static final ClassDesc GATE = ClassDesc.of("decaf.rt.real.launch.Gate");
    private static final MethodTypeDesc NOTHING = MethodTypeDesc.of(ConstantDescs.CD_void);
    private static final MethodTypeDesc TEXT = MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_String);
    private static final MethodTypeDesc TEXTS =
            MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_String, ConstantDescs.CD_String);
    private static final MethodTypeDesc THROWN = MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_Throwable);
    private static final MethodTypeDesc GET_TEXT = MethodTypeDesc.of(ConstantDescs.CD_String);
    private static final ClassDesc CONTAINER = ClassDesc.of("net.fabricmc.loader.api.entrypoint.EntrypointContainer");
    private static final ClassDesc MOD = ClassDesc.of("net.fabricmc.loader.api.ModContainer");
    private static final ClassDesc METADATA = ClassDesc.of("net.fabricmc.loader.api.metadata.ModMetadata");

    private static boolean calls(CodeElement element, String owner, String name) {
        return element instanceof InvokeInstruction call
                && call.owner().asInternalName().equals(owner)
                && call.name().equalsString(name);
    }

    private static byte[] method(ClassFile file, byte[] bytes, String name, String descriptor, CodeTransform change) {
        int[] found = {0};
        ClassTransform transform = (builder, element) -> {
            if (element instanceof MethodModel method
                    && method.methodName().equalsString(name)
                    && method.methodType().equalsString(descriptor)) {
                found[0]++;
                builder.transformMethod(method, MethodTransform.transformingCode(change));
            } else {
                builder.with(element);
            }
        };
        byte[] changed = file.transformClass(file.parse(bytes), transform);
        if (found[0] != 1) throw new IllegalStateException(name + descriptor + " found " + found[0] + " times");
        return changed;
    }

    /** {@code FabricLoaderImpl#invokeEntrypoints} telling {@link Gate} each step; its own code is kept. */
    public static byte[] invokeEntrypoints(byte[] bytes) {
        Recorder recorder = new Recorder();
        byte[] changed = method(ClassFile.of(), bytes, "invokeEntrypoints",
                "(Ljava/lang/String;Ljava/lang/Class;Ljava/util/function/Consumer;)V", recorder);
        if (recorder.returns < 1 || recorder.throwing != 1 || recorder.entered != 1 || recorder.accepted != 1
                || recorder.gathered != 1) {
            throw new IllegalStateException("invokeEntrypoints has another shape");
        }
        return changed;
    }

    private static final class Recorder implements CodeTransform {
        int returns, throwing, entered, accepted, gathered;
        private boolean started, inHandler;
        private Label handler;
        private int container = -1, caught = -1;

        @Override
        public void accept(CodeBuilder code, CodeElement element) {
            if (element instanceof ExceptionCatch range) handler = range.handler();
            if (!started && element instanceof Instruction) {
                started = true;
                code.aload(1).invokestatic(GATE, "stage", TEXT);
            }
            if (element instanceof LabelTarget target && target.label().equals(handler)) inHandler = true;
            if (element instanceof StoreInstruction store && inHandler && caught < 0) caught = store.slot();
            if (element instanceof LoadInstruction load) container = load.slot();
            if (calls(element, "net/fabricmc/loader/api/entrypoint/EntrypointContainer", "getEntrypoint")) {
                entered++;
                int slot = container;
                code.aload(slot).invokeinterface(CONTAINER, "getProvider", MethodTypeDesc.of(MOD))
                        .invokeinterface(MOD, "getMetadata", MethodTypeDesc.of(METADATA))
                        .invokeinterface(METADATA, "getId", GET_TEXT)
                        .aload(slot).invokeinterface(CONTAINER, "getDefinition", GET_TEXT)
                        .invokestatic(GATE, "enter", TEXTS);
            }
            if (calls(element, "net/fabricmc/loader/impl/util/ExceptionUtil", "gatherExceptions")) {
                if (caught < 0) throw new IllegalStateException("invokeEntrypoints catches in another place");
                gathered++;
                code.aload(caught).invokestatic(GATE, "threw", THROWN);
            }
            if (element instanceof ReturnInstruction) {
                returns++;
                code.invokestatic(GATE, "stageEnd", NOTHING);
            }
            if (element instanceof ThrowInstruction) {
                throwing++;
                code.invokestatic(GATE, "stageThrew", NOTHING);
            }
            code.with(element);
            if (calls(element, "java/util/function/Consumer", "accept")) {
                accepted++;
                code.invokestatic(GATE, "returned", NOTHING);
            }
        }
    }

    /** Whether {@code loader} is the one Knot defines the game's classes in. */
    public static boolean isKnot(ClassLoader loader) {
        return loader != null && loader.getClass().getName().equals("net.fabricmc.loader.impl.launch.knot.KnotClassLoader");
    }

    private static final String MAIN = "([Ljava/lang/String;)V";

    private static boolean makes(CodeElement element, String type) {
        return element instanceof NewObjectInstruction made && made.className().asInternalName().equals(type);
    }

    /**
     * The game's {@code Main} with an end in its {@code main(String[])}: right before the one
     * {@code new type}, {@link Gate#stop} and then a throw, should that ever come back. What Mixins
     * put before that instruction still runs. Nothing leads to the rest any more, and the class
     * file writer replaces code nothing leads to by {@code nop}s, so the class the JVM defines does
     * not hold it at all; this method checks that. The debugger's names for local variables go too:
     * they would name slots only the cut code had, which the JVM refuses.
     *
     * @throws IllegalStateException when the instruction is not there once, or an instruction that
     *     names one of {@code after} is left
     */
    public static byte[] stopMain(byte[] bytes, String[] after, String type, ClassLoader game) {
        int[] found = {0};
        // A frame may need the common superclass of two game classes. Only their files are read.
        ClassFile file = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                ClassHierarchyResolver.defaultResolver().orElse(ClassHierarchyResolver.ofResourceParsing(game))));
        byte[] changed = method(file, bytes, "main", MAIN, (code, element) -> {
            if (element instanceof LocalVariable || element instanceof LocalVariableType) return;
            if (makes(element, type)) {
                found[0]++;
                code.invokestatic(GATE, "stop", NOTHING).aconst_null().athrow();
            }
            code.with(element);
        });
        if (found[0] != 1) throw new IllegalStateException("the game's main makes " + type + " in " + found[0] + " places");
        int stops = 0;
        for (CodeElement element : code(ClassFile.of().parse(changed)).elementList()) {
            if (!(element instanceof Instruction instruction)) continue;
            if (calls(instruction, "decaf/rt/real/launch/Gate", "stop")) stops++;
            for (String late : after) {
                if (names(text(instruction), late)) throw new IllegalStateException("the game's main still names " + late);
            }
        }
        if (stops != 1) throw new IllegalStateException("the game's main has " + stops + " stops");
        return changed;
    }

    private static CodeModel code(ClassModel model) {
        for (MethodModel method : model.methods()) {
            if (method.methodName().equalsString("main") && method.methodType().equalsString(MAIN)) {
                return method.code().orElseThrow();
            }
        }
        throw new IllegalStateException("the game's Main has no main(String[])");
    }

    private static String text(Instruction instruction) {
        String text = instruction.toString();
        if (instruction instanceof InvokeInstruction call) {
            text += " " + call.owner().asInternalName() + "." + call.name().stringValue() + call.type().stringValue();
        }
        return text;
    }

    /**
     * What {@code main(String[])} of the game's class {@code bytes}, as Knot defines it (Fabric's
     * own patches and every Mixin applied), runs before the {@code new type} that the launch stops
     * at. It follows every branch, switch and exception handler from the first instruction and
     * ends at that one. Rows: the instruction counts, the calls left in code order, the calls of
     * handlers that Mixins put into code that is cut, and which of the classes {@code after} only
     * cut code names.
     *
     * @throws IllegalStateException when code naming one of them is left, when none of it is there
     *     to cut, or when the stop or Fabric's hook is not left
     */
    public static String[] main(byte[] bytes, String[] after, String type) {
        ClassModel model = ClassFile.of().parse(bytes);
        CodeModel code = code(model);
        List<CodeElement> elements = code.elementList();
        Map<Label, Integer> at = new HashMap<>();
        for (int i = 0; i < elements.size(); i++) {
            if (elements.get(i) instanceof LabelTarget target) at.put(target.label(), i);
        }
        boolean[] reached = new boolean[elements.size()];
        ArrayDeque<Integer> work = new ArrayDeque<>();
        work.add(0);
        while (!work.isEmpty()) {
            int i = work.remove();
            if (i >= elements.size() || reached[i]) continue;
            reached[i] = true;
            CodeElement element = elements.get(i);
            if (!(element instanceof Instruction instruction)) {
                work.add(i + 1);
                continue;
            }
            for (ExceptionCatch range : code.exceptionHandlers()) {
                if (at.get(range.tryStart()) <= i && i < at.get(range.tryEnd())) work.add(at.get(range.handler()));
            }
            boolean next = true;
            switch (instruction) {
                case BranchInstruction branch -> {
                    work.add(at.get(branch.target()));
                    next = branch.opcode() != Opcode.GOTO && branch.opcode() != Opcode.GOTO_W;
                }
                case LookupSwitchInstruction choice -> {
                    work.add(at.get(choice.defaultTarget()));
                    for (SwitchCase one : choice.cases()) work.add(at.get(one.target()));
                    next = false;
                }
                case TableSwitchInstruction choice -> {
                    work.add(at.get(choice.defaultTarget()));
                    for (SwitchCase one : choice.cases()) work.add(at.get(one.target()));
                    next = false;
                }
                case ReturnInstruction end -> next = false;
                case ThrowInstruction end -> next = false;
                default -> next = !makes(instruction, type);
            }
            if (next) work.add(i + 1);
        }
        int left = 0, cut = 0, hooks = 0, stops = 0;
        TreeSet<String> kept = new TreeSet<>(), dropped = new TreeSet<>();
        List<String> leftCalls = new ArrayList<>(), cutHandlers = new ArrayList<>();
        String self = model.thisClass().asInternalName();
        for (int i = 0; i < reached.length; i++) {
            if (!(elements.get(i) instanceof Instruction instruction)) continue;
            if (reached[i]) left++; else cut++;
            if (makes(instruction, type)) {
                if (reached[i]) stops++;
                continue;
            }
            if (instruction instanceof InvokeInstruction call) {
                String called = call.owner().asInternalName() + "." + call.name().stringValue();
                if (reached[i]) {
                    leftCalls.add(called);
                    if (calls(call, HOOKS, "startServer")) hooks++;
                } else if (call.owner().asInternalName().equals(self) && called.contains("$")) {
                    cutHandlers.add(called);
                }
            }
            for (String late : after) {
                if (names(text(instruction), late)) (reached[i] ? kept : dropped).add(late);
            }
        }
        if (hooks == 0) throw new IllegalStateException("the game's main does not call Fabric's hook");
        if (stops == 0) throw new IllegalStateException("the game's main does not make " + type);
        if (dropped.isEmpty()) throw new IllegalStateException("the game's main names nothing after the stop");
        if (!kept.isEmpty()) throw new IllegalStateException("the game's main reaches " + kept + " without passing the stop");
        List<String> rows = new ArrayList<>();
        rows.add("left " + left);
        rows.add("cut " + cut);
        rows.add("hooks " + hooks);
        rows.add("stops " + stops);
        for (String late : dropped) rows.add("after " + late);
        for (String handler : cutHandlers) rows.add("cut-handler " + handler);
        for (String call : leftCalls) rows.add("call " + call);
        return rows.toArray(new String[0]);
    }

    /** {@code name} (internal form) as a whole name in {@code text}, dotted or slashed. */
    private static boolean names(String text, String name) {
        String plain = text.replace('.', '/');
        for (int at = plain.indexOf(name); at >= 0; at = plain.indexOf(name, at + 1)) {
            int end = at + name.length();
            boolean starts = at == 0 || !Character.isJavaIdentifierPart(plain.charAt(at - 1)) && plain.charAt(at - 1) != '/'
                    || plain.charAt(at - 1) == 'L';
            if (starts && (end == plain.length() || !Character.isJavaIdentifierPart(plain.charAt(end)))) return true;
        }
        return false;
    }
}
