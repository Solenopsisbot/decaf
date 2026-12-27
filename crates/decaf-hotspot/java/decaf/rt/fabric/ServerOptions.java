package decaf.rt.fabric;

import static java.lang.classfile.Opcode.*;
import static java.lang.constant.ConstantDescs.*;

import decaf.rt.Bridge;
import decaf.rt.Driver;
import decaf.rt.sandbox.Tweaks;
import java.lang.classfile.*;
import java.lang.classfile.attribute.CodeAttribute;
import java.lang.classfile.constantpool.ClassEntry;
import java.lang.classfile.instruction.*;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.*;
import java.util.function.Consumer;
import java.util.function.Predicate;

/**
 * A closed computation on jopt-simple 5.0.4, the pinned server library.
 * Only local parser/spec/result objects in a proved method use this model.
 * There are no replacement library classes, global permissions or callbacks.
 * See docs/hotspot/fabric.md for the input hash and empty-parse proof.
 */
public final class ServerOptions {
    private static final String ROOT = "joptsimple/";
    private static final String PARSER = ROOT + "OptionParser";
    private static final String SET = ROOT + "OptionSet";
    private static final String CONVERTER = ROOT + "util/PathConverter";
    private static final String PARSE = "([Ljava/lang/String;)Ljoptsimple/OptionSet;";
    private final Map<String, Spec> recognized = new HashMap<>();
    private final Spec positional = new Spec(this, "[arguments]", false);
    private boolean allowUnknown;

    /** Recheck the launch and every negative class lookup, including on a rewrite-cache hit. */
    public ServerOptions(Class<?> caller) {
        if (!(caller.getClassLoader() instanceof FabricClassLoader loader)
                || loader != Driver.loader || !loader.activeOptionSession() || !loader.canModelOptions()) {
            throw Bridge.countAndRefuse(PARSER, "<init>", "()V", "unverified server option parser");
        }
        recognized.put(positional.name, positional);
    }

    public Spec accepts(String name) {
        var spec = new Spec(this, name, false);
        recognized.put(name, spec);
        return spec;
    }

    public void allowsUnrecognizedOptions() {
        allowUnknown = true;
    }

    public static final class Spec {
        private final ServerOptions parser;
        private final String name;
        private final boolean takesArgument;
        private Converter converter;

        private Spec(ServerOptions parser, String name, boolean takesArgument) {
            this.parser = parser;
            this.name = name;
            this.takesArgument = takesArgument;
        }

        // The argument is required only when this option occurs. This does not
        // mark the option itself as required. It replaces the builder by a fresh spec.
        public Spec withRequiredArg() {
            var arg = new Spec(parser, name, true);
            parser.recognized.put(name, arg);
            return arg;
        }

        public Spec withValuesConvertedBy(Converter converter) {
            if (!takesArgument) throw Bridge.refuse("converter on flag");
            this.converter = Objects.requireNonNull(converter);
            return this;
        }
    }

    /** The library constructor only stores the array. No path is ever converted here. */
    public static final class Converter {
        private final Object[] properties;

        public Converter(Object[] properties) {
            if (properties.length != 0) throw Bridge.refuse("unsupported option path properties");
            this.properties = properties;
        }
    }

    public Result parse(String[] args) {
        // Check the actual operand, not a fact about some earlier launch array.
        if (args == null || args.length != 0) {
            throw Bridge.countAndRefuse(PARSER, "parse", PARSE, "unverified server option input");
        }
        return new Result(this);
    }

    public static final class Result {
        private final Map<Spec, List<Object>> detected = new IdentityHashMap<>();
        private final Map<String, List<Object>> defaults = new HashMap<>();

        private Result(ServerOptions parser) {
            // The accepted builders install no default values or required options.
            for (String name : parser.recognized.keySet()) defaults.put(name, List.of());
            // OptionParser.parse always adds the non-option spec before testing hasMore.
            detected.put(parser.positional, List.of());
        }

        public boolean has(Spec spec) {
            return detected.containsKey(spec);
        }

        public Object valueOf(Spec spec) {
            List<Object> values = detected.get(spec);
            if (values == null || values.isEmpty()) values = defaults.get(spec.name);
            return values.isEmpty() ? null : values.getFirst();
        }
    }

    // Every class in the pinned 5.0.4 jar, including internal collaborators.
    private static final String[] CLASSES = {
            "AbstractOptionSpec", "AlternativeLongOptionSpec", "ArgumentAcceptingOptionSpec", "ArgumentList",
            "BuiltinHelpFormatter$1", "BuiltinHelpFormatter", "HelpFormatter",
            "IllegalOptionSpecificationException", "MissingRequiredOptionsException",
            "MultipleArgumentsForOptionException", "NoArgumentOptionSpec", "NonOptionArgumentSpec",
            "OptionArgumentConversionException", "OptionDeclarer", "OptionDescriptor", "OptionException",
            "OptionMissingRequiredArgumentException", "OptionParser", "OptionParserState$1",
            "OptionParserState$2", "OptionParserState", "OptionSet", "OptionSpec", "OptionSpecBuilder",
            "OptionSpecTokenizer", "OptionalArgumentOptionSpec", "ParserRules", "RequiredArgumentOptionSpec",
            "UnavailableOptionException", "UnconfiguredOptionException", "UnrecognizedOptionException",
            "ValueConversionException", "ValueConverter", "internal/AbbreviationMap", "internal/Classes",
            "internal/Columns", "internal/ConstructorInvokingValueConverter", "internal/Messages",
            "internal/MethodInvokingValueConverter", "internal/OptionNameMap", "internal/Reflection",
            "internal/ReflectionException", "internal/Row", "internal/Rows", "internal/SimpleOptionNameMap",
            "internal/Strings", "util/DateConverter", "util/EnumConverter", "util/InetAddressConverter",
            "util/KeyValuePair", "util/PathConverter", "util/PathProperties$1", "util/PathProperties$2",
            "util/PathProperties$3", "util/PathProperties$4", "util/PathProperties$5",
            "util/PathProperties$6", "util/PathProperties", "util/RegexMatcher",
    };

    static boolean absent(Predicate<String> unprovided) {
        for (String name : CLASSES) if (!unprovided.test(ROOT + name)) return false;
        return true;
    }

    static boolean unguarded(String[][] guards, Tweaks.Table table) {
        for (String[] group : guards) {
            for (String name : group) if (name.replace('.', '/').startsWith(ROOT)) return false;
        }
        for (var keys : List.of(table.classes().keySet(), table.methods().keySet(), table.fields().keySet(),
                table.injected().keySet(), table.enums().keySet())) {
            for (String key : keys) if (key.contains(ROOT)) return false;
        }
        for (var injected : table.injected().values()) {
            for (String iface : injected) if (iface.contains(ROOT)) return false;
        }
        return true;
    }

    static boolean referencesParser(ClassModel model) {
        for (var entry : model.constantPool()) {
            if (entry instanceof ClassEntry cls && cls.name().equalsString(PARSER)) return true;
        }
        return false;
    }

    static Map<String, Map<Integer, Consumer<CodeBuilder>>> plan(
            ClassModel model, Set<String> rewritten, Predicate<CodeElement> changed) {
        var result = new HashMap<String, Map<Integer, Consumer<CodeBuilder>>>();
        var keys = new HashSet<String>();
        for (MethodModel method : model.methods()) {
            String key = method.methodName().stringValue() + method.methodType().stringValue();
            // JVM names may contain '('. A method name plus descriptor can collide
            // with another pair. Never reuse a proof at another method's offsets.
            if (!keys.add(key)) return Map.of();
            if (!rewritten.contains(key) || !(method.code().orElse(null) instanceof CodeAttribute body)) continue;
            var proof = new Proof(model.thisClass().asSymbol(), method, changed);
            if (proof.matches(body)) result.put(key, proof.sites);
        }
        return result;
    }

    private static final ClassDesc MODEL = ClassDesc.of("decaf.rt.fabric.ServerOptions");
    private static final ClassDesc SPEC = MODEL.nested("Spec");
    private static final ClassDesc PATH = MODEL.nested("Converter");
    private static final ClassDesc RESULT = MODEL.nested("Result");

    /**
     * Prove a straight-line creation/configuration/parse followed exclusively by
     * local option queries. Keep the input producer, every original load/store,
     * all branches, and the ordinary sandbox on every other instruction.
     */
    private static final class Proof {
        private final ClassDesc caller;
        private final Predicate<CodeElement> changed;
        private final List<Instruction> ins = new ArrayList<>();
        private final List<Integer> offsets = new ArrayList<>();
        private final Set<Integer> targets = new HashSet<>();
        private final Set<Integer> reserved = new HashSet<>();
        private final Set<Integer> specs = new HashSet<>();
        private final Set<String> names = new HashSet<>();
        private final Map<Integer, Consumer<CodeBuilder>> sites = new HashMap<>();
        private int p, parser, result;

        Proof(ClassDesc caller, MethodModel method, Predicate<CodeElement> changed) {
            this.caller = caller;
            this.changed = changed;
            int count = (method.flags().flagsMask() & ClassFile.ACC_STATIC) == 0 ? 1 : 0;
            for (var type : method.methodTypeSymbol().parameterList()) count += TypeKind.from(type).slotSize();
            for (int i = 0; i < count; i++) occupied.add(i);
        }

        // Occupied slots cannot be claimed for a model object, even a wide value's second slot.
        private final Set<Integer> occupied = new HashSet<>();

        boolean matches(CodeAttribute code) {
            int bci = 0;
            for (var element : code) {
                if (!(element instanceof Instruction i)) continue;
                if (i instanceof DiscontinuedInstruction || i instanceof LookupSwitchInstruction
                        || i instanceof TableSwitchInstruction) return false;
                if (i instanceof BranchInstruction jump) targets.add(code.labelToBci(jump.target()));
                ins.add(i);
                offsets.add(bci);
                bci += i.sizeInBytes();
            }
            if (bci != code.codeLength()) return false;
            for (var handler : code.exceptionHandlers()) {
                targets.add(code.labelToBci(handler.handler()));
                targets.add(code.labelToBci(handler.tryStart()));
            }
            while (p < ins.size() && !allocation(PARSER)) {
                Instruction i = ins.get(p++);
                if (i instanceof BranchInstruction || i instanceof ReturnInstruction
                        || i.opcode() == ATHROW || libraryInstruction(i)) return false;
                rememberLocal(i);
            }
            if (p == ins.size() || !constructParser()) return false;
            while (load(p) == parser && literal(p + 1) != null) {
                if (!option()) return false;
            }
            if (specs.isEmpty() || load(p) != parser) return false;
            if (call(p + 1, INVOKEVIRTUAL, PARSER, "allowsUnrecognizedOptions", "()V")) {
                p++;
                if (!virtual(MODEL, CD_void)) return false;
            }
            if (load(p) != parser || load(p + 1) < 0 || reserved.contains(load(p + 1))) return false;
            occupied.add(load(p + 1));
            p += 2;
            if (!call(p, INVOKEVIRTUAL, PARSER, "parse", PARSE)
                    || !virtual(MODEL, RESULT, CD_String.arrayType()) || (result = store()) < 0
                    || p >= ins.size()) return false;

            // No branch or exception handler can enter the construction or skip its stores.
            int end = offsets.get(p);
            for (int target : targets) if (target < end) return false;
            boolean queried = false;
            while (p < ins.size()) {
                if (load(p) == result) {
                    if (!query()) return false;
                    queried = true;
                } else {
                    Instruction i = ins.get(p++);
                    if (libraryInstruction(i) || touchesReserved(i)) return false;
                }
            }
            return queried;
        }

        private boolean constructParser() {
            if (!replace(c -> c.new_(MODEL)) || !take(DUP)
                    || !call(p, INVOKESPECIAL, PARSER, "<init>", "()V")
                    || !replace(c -> c.ldc(caller).invokespecial(MODEL, "<init>", MethodTypeDesc.of(CD_void, CD_Class)))) {
                return false;
            }
            return (parser = store()) >= 0;
        }

        private boolean option() {
            String name = literal(++p);
            // Unique, bounded ASCII alphanumerics are legal under ParserRules and
            // cannot alias [arguments]. No dynamic names or description overloads.
            if (name.isEmpty() || name.length() > 64 || !names.add(name)) return false;
            for (int n = 0; n < name.length(); n++) {
                char ch = name.charAt(n);
                if (ch > 127 || !Character.isLetterOrDigit(ch)) return false;
            }
            p++;
            if (!call(p, INVOKEVIRTUAL, PARSER, "accepts", "(Ljava/lang/String;)Ljoptsimple/OptionSpecBuilder;")
                    || !virtual(MODEL, SPEC, CD_String)) return false;
            if (call(p, INVOKEVIRTUAL, ROOT + "OptionSpecBuilder", "withRequiredArg",
                    "()Ljoptsimple/ArgumentAcceptingOptionSpec;")) {
                if (!virtual(SPEC, SPEC)) return false;
                if (allocation(CONVERTER) && !converter()) return false;
            }
            int slot = store();
            return slot >= 0 && specs.add(slot);
        }

        private boolean converter() {
            if (!replace(c -> c.new_(PATH)) || !take(DUP) || !take(ICONST_0)
                    || !(at(p) instanceof NewReferenceArrayInstruction a)
                    || !a.componentType().name().equalsString(ROOT + "util/PathProperties")
                    || !replace(c -> c.anewarray(CD_Object))
                    || !call(p, INVOKESPECIAL, CONVERTER, "<init>", "([Ljoptsimple/util/PathProperties;)V")
                    || !replace(c -> c.invokespecial(PATH, "<init>", MethodTypeDesc.of(CD_void, CD_Object.arrayType())))) {
                return false;
            }
            return call(p, INVOKEVIRTUAL, ROOT + "ArgumentAcceptingOptionSpec", "withValuesConvertedBy",
                    "(Ljoptsimple/ValueConverter;)Ljoptsimple/ArgumentAcceptingOptionSpec;")
                    && virtual(SPEC, SPEC, PATH);
        }

        private boolean query() {
            if (p + 2 >= ins.size() || !specs.contains(load(p + 1))
                    || targets.contains(offsets.get(p + 1)) || targets.contains(offsets.get(p + 2))) return false;
            p += 2;
            if (call(p, INVOKEVIRTUAL, SET, "has", "(Ljoptsimple/OptionSpec;)Z")) {
                return virtual(RESULT, CD_boolean, SPEC);
            }
            return call(p, INVOKEVIRTUAL, SET, "valueOf", "(Ljoptsimple/OptionSpec;)Ljava/lang/Object;")
                    && virtual(RESULT, CD_Object, SPEC);
        }

        private boolean virtual(ClassDesc owner, ClassDesc returns, ClassDesc... params) {
            String name = ((InvokeInstruction) ins.get(p)).name().stringValue();
            return replace(c -> c.invokevirtual(owner, name, MethodTypeDesc.of(returns, params)));
        }

        private boolean replace(Consumer<CodeBuilder> replacement) {
            if (changed.test(ins.get(p))) return false;
            sites.put(offsets.get(p++), replacement);
            return true;
        }

        private boolean call(int at, Opcode opcode, String owner, String name, String desc) {
            return at(at) instanceof InvokeInstruction i && i.opcode() == opcode && !i.isInterface()
                    && i.owner().name().equalsString(owner) && i.name().equalsString(name) && i.type().equalsString(desc);
        }

        private Instruction at(int n) {
            return n < ins.size() ? ins.get(n) : null;
        }

        private boolean take(Opcode opcode) {
            return p < ins.size() && ins.get(p++).opcode() == opcode;
        }

        private boolean allocation(String owner) {
            return at(p) instanceof NewObjectInstruction n && n.className().name().equalsString(owner);
        }

        private static boolean libraryInstruction(Instruction i) {
            return i instanceof InvokeInstruction m && m.owner().asInternalName().startsWith(ROOT)
                    || i instanceof NewObjectInstruction n && n.className().asInternalName().startsWith(ROOT)
                    || i instanceof NewReferenceArrayInstruction a && a.componentType().asInternalName().startsWith(ROOT);
        }

        private String literal(int n) {
            return at(n) instanceof ConstantInstruction.LoadConstantInstruction c
                    && c.constantValue() instanceof String s ? s : null;
        }

        private int load(int n) {
            return at(n) instanceof LoadInstruction l && l.typeKind() == TypeKind.REFERENCE ? l.slot() : -1;
        }

        private int store() {
            if (!(at(p) instanceof StoreInstruction s) || s.typeKind() != TypeKind.REFERENCE
                    || occupied.contains(s.slot()) || !reserved.add(s.slot())) return -1;
            p++;
            return s.slot();
        }

        private void rememberLocal(Instruction i) {
            if (i instanceof LoadInstruction l) occupy(l.slot(), l.typeKind());
            if (i instanceof StoreInstruction s) occupy(s.slot(), s.typeKind());
            if (i instanceof IncrementInstruction inc) occupied.add(inc.slot());
        }

        private void occupy(int slot, TypeKind kind) {
            occupied.add(slot);
            if (kind.slotSize() == 2) occupied.add(slot + 1);
        }

        private boolean touchesReserved(Instruction i) {
            if (i instanceof LoadInstruction l) return overlaps(l.slot(), l.typeKind());
            if (i instanceof StoreInstruction s) return overlaps(s.slot(), s.typeKind());
            return i instanceof IncrementInstruction inc && reserved.contains(inc.slot());
        }

        private boolean overlaps(int slot, TypeKind kind) {
            return reserved.contains(slot) || kind.slotSize() == 2 && reserved.contains(slot + 1);
        }
    }
}
