package decaf.rt.sandbox;

import static java.lang.constant.ConstantDescs.*;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.Label;
import java.lang.classfile.Opcode;
import java.lang.classfile.TypeKind;
import java.lang.classfile.constantpool.MethodHandleEntry;
import java.lang.classfile.instruction.ArrayStoreInstruction;
import java.lang.classfile.instruction.BranchInstruction;
import java.lang.classfile.instruction.ConstantInstruction.LoadConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.MonitorInstruction;
import java.lang.classfile.instruction.NewMultiArrayInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.DynamicConstantDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

import decaf.rt.Bridge;
import decaf.rt.sandbox.Policy.Action;

/** A pass over each mod class, before definition and after any mod bytecode transformers. */
public final class Rewrite {
    /**
     * H7 adversarial round 2: the mod loader names the classes it defines itself or models
     * (a mod jar's copy of a library, a game shim), which are never parent library classes.
     * See {@link LibraryPolicy#library}.
     */
    public static void localClasses(java.util.function.Predicate<String> loader) {
        LibraryPolicy.modCopies(loader);
    }

    private static final ClassDesc BOUNDARY = ClassDesc.of("decaf.rt.sandbox.Boundary");
    private static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");
    private static final ClassDesc MOD_THREADS = ClassDesc.of("decaf.rt.sandbox.ModThreads");
    private static final MethodTypeDesc CHECK_STRING = MethodTypeDesc.of(CD_String, CD_String);
    private static final ClassDesc OBJECTS = CD_Object.arrayType();
    private static final ClassDesc FORMAT_CALL = ClassDesc.of("decaf.rt.sandbox.ModThreads$FormatCall");
    private static final MethodTypeDesc ON_CONSTRUCT = MethodTypeDesc.of(
            CD_void, ClassDesc.of("java.lang.Thread"), CD_String);
    /** The name prefix of a method-reference forwarder ({@code lambda}); {@code MojangLogging} reads it. */
    static final String FORWARDER_PREFIX = "$decaf$sandbox$";

    private static final DirectMethodHandleDesc LINK = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, BOUNDARY, "link",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType,
                    CD_String, CD_String, CD_String, CD_int, CD_int));

    private static final DirectMethodHandleDesc LINK_FIELD = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, BOUNDARY, "linkStaticField",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_Class));

    private static final ClassFile CLASS_FILE = ClassFile.of();
    private static final ConcurrentHashMap<String, Optional<Shape>> JDK_SHAPES = new ConcurrentHashMap<>();

    private final ClassInputs inputs;
    private final ConcurrentHashMap<String, Shape> shapes = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<String, Chain> chains = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<Member, Resolution> sites = new ConcurrentHashMap<>();

    /** Release transient class-shape and call-site resolution caches after startup. */
    public void clearTransientCaches() {
        shapes.clear();
        chains.clear();
        sites.clear();
    }

    /**
     * H7 adversarial round: {@code selecting} holds the declarations a call selects again in
     * the receiver's class (abstract methods and interface defaults; not private or static
     * interface methods, which run as resolved). It feeds {@link #selects}.
     */
    private record Shape(String superclass, List<String> interfaces, Set<String> methods,
            Set<String> selecting) {}
    private record Chain(Set<String> gatedOwners, Set<String> inputs) {}
    private record Member(String owner, String name, String descriptor, int kind) {}
    private record Resolution(Site site, Set<String> inputs) {}

    public static boolean platformOwner(String owner) { return Policy.jdk(owner); }

    public Rewrite(ClassInputs inputs) {
        this.inputs = inputs;
    }

    /**
     * H7 (docs/hotspot/mixin.md): {@code type} (internal name) is defined from woven bytes,
     * which {@link ClassInputs#woven} now answers. Forget its shape and every chain and site
     * resolved through it: a class rewritten earlier may have read its jar bytes.
     */
    public void woven(String type) {
        shapes.remove(type);
        chains.values().removeIf(chain -> chain.inputs().contains(type));
        sites.values().removeIf(resolution -> resolution.inputs().contains(type));
    }

    public void validate(ClassModel model) {
        validate(model, null);
    }

    /**
     * {@code bytes}, when given, are the class file {@code model} parsed: the calls-r4 ruling 1
     * scan ({@link StandardSystemPropertyScan}) then runs only on a class file that contains the
     * bytes {@code StandardSystemProperty} at all, which almost none do.
     */
    public void validate(ClassModel model, byte[] bytes) {
        for (var m : model.methods()) {
            if ((m.flags().flagsMask() & ClassFile.ACC_NATIVE) != 0) {
                throw Bridge.refuse(model.thisClass().asInternalName() + "#native member");
            }
        }
        if (bytes == null || StandardSystemPropertyScan.mayMention(bytes)) {
            String where = StandardSystemPropertyScan.declared(model);
            if (where != null) {
                throw Bridge.refuse(model.thisClass().asInternalName() + " names "
                        + LibraryPolicy.STANDARD_SYSTEM_PROPERTY + " (" + where + ")");
            }
        }
    }

    /** Cheap O(1) checks that do not require hierarchy resolution or site cache lookups. */
    public boolean fastNeeds(CodeElement element) {
        if (placeholderUse(element) || filteredArray(element) != null) return true;
        return switch (element) {
            case FieldInstruction f -> consoleField(f) || deniedField(f) || guardedLibraryField(f);
            case TypeCheckInstruction t -> executorCast(t);
            case LoadConstantInstruction c -> unsafeConstant(c.constantValue())
                    || StandardSystemPropertyScan.constant(c.constantValue());
            // H6: a construction of a modelled JDK stream class is swapped for its stand-in
            // (`Pass.rewrite`). A string switch, so it belongs with the O(1) checks, which
            // `ModClassLoader.rewrittenMethods`' single-pass scan reads directly.
            case NewObjectInstruction n -> FileStreams.modelledClass(n.className().asInternalName()) != null;
            default -> false;
        };
    }

    public boolean needsInvoke(InvokeInstruction i) {
        // H6: `getClass()` through any owner is rewritten so a stand-in reports its JDK class.
        // Stage 1 (M11'/M20): `toString()` / String-returning formatters & sinks pass through
        // the same guards for direct calls and method references.
        return handleConversion(i) || gameInterface(i) || site(i).action != Action.PASS || getClassCall(i)
                || memoryPrinterConstructor(i) || checkedStringResult(i) || stringSink(i) != null;
    }

    /**
     * Whether {@link LoaderWatch} looks at the operands of {@code element}. It changes nothing the
     * call does, so it is no part of {@link #needs}, which says where a call must stay as the
     * boundary writes it: only the methods to rewrite ask this.
     */
    public boolean watches(CodeElement element) {
        return switch (element) {
            case InvokeInstruction i -> watched(i) != null;
            case InvokeDynamicInstruction i -> watchedReference(i) != null;
            default -> false;
        };
    }

    /** The operands of a call that may be the mod loader, and the class its member is declared in. */
    private record Watch(String owner, boolean[] operands, boolean counted) {}

    private Watch watched(InvokeInstruction i) {
        String owner = i.owner().asInternalName();
        // Decaf's own classes are refused to mods; an array has only the JVM's members.
        if (owner.startsWith("[") || owner.startsWith("decaf/")) return null;
        String name = i.name().stringValue(), type = i.type().stringValue();
        if (i.opcode() == Opcode.INVOKESTATIC && type.lastIndexOf('L', type.indexOf(')')) < 0) return null;
        String declared = owner;
        if (!Policy.jdk(owner) && inputs.modClass(owner)) {
            Set<String> dependencies = new HashSet<>();
            declared = declaration(owner, name + type, new HashSet<>(), dependencies);
            inputs.dependAll(dependencies);
            // B-KS4: an INVOKEINTERFACE or abstract/selecting INVOKEVIRTUAL on a mod type can
            // dispatch at runtime to an inherited JDK or library method (e.g. SimpleVerifier or
            // TreeMap). Never skip LoaderWatch on polymorphic mod declarations; RealLoads.seenBy
            // skips true mod implementations at runtime.
            boolean polymorphicMod = i.opcode() == Opcode.INVOKEINTERFACE
                    || (i.opcode() == Opcode.INVOKEVIRTUAL && !declared.isEmpty()
                        && shape(declared, dependencies).selecting.contains(name + type));
            if (!declared.isEmpty() && !Policy.jdk(declared) && inputs.modClass(declared) && !polymorphicMod) {
                return null;
            }
            // Fail closed when the declaring class cannot be resolved from class inputs: watch
            // operands against `owner` and let runtime dispatch decide whether mod code runs.
            if (declared.isEmpty()) declared = owner;
        }
        boolean[] operands = LoaderWatch.operands(declared, name, type, i.opcode() == Opcode.INVOKESTATIC);
        if (operands == null) return null;
        // A counted or refused call never reaches the member here. In the real launch it does.
        Action action = site(i).action;
        return new Watch(declared, operands, action == Action.COUNT || action == Action.REFUSE);
    }

    /** The member a method reference names, when {@link #watched} looks at its operands. */
    private InvokeInstruction watchedReference(InvokeDynamicInstruction i) {
        if (!isLambda(i.bootstrapMethod()) || i.bootstrapArgs().size() < 2
                || !(i.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc h)
                || !(i.invokedynamic().bootstrap().arguments().get(1) instanceof MethodHandleEntry handle)) return null;
        Opcode opcode = switch (h.kind()) {
            case INTERFACE_VIRTUAL -> Opcode.INVOKEINTERFACE;
            case VIRTUAL -> Opcode.INVOKEVIRTUAL;
            case STATIC, INTERFACE_STATIC -> Opcode.INVOKESTATIC;
            case SPECIAL, INTERFACE_SPECIAL, CONSTRUCTOR -> Opcode.INVOKESPECIAL;
            default -> null;
        };
        if (opcode == null) return null;
        InvokeInstruction call = InvokeInstruction.of(opcode, handle.reference());
        return watched(call) == null ? null : call;
    }

    /** The WorldVersion interface shares name() with other interfaces.
     * For the adjacent read of the pinned built-in record, there is only one
     * possible receiver. Every path taking an actual receiver retains SELECT. */
    public boolean selectsWorldVersionName(InvokeInstruction call) {
        if (call.opcode() != Opcode.INVOKEINTERFACE || !call.isInterface()
                || !call.owner().asInternalName().equals("net/minecraft/WorldVersion")
                || !call.name().equalsString("name") || !call.type().equalsString("()Ljava/lang/String;")
                || fastNeeds(call) || gameInterface(call) || checkedStringResult(call)
                || stringSink(call) != null) return false;
        Site dispatch = site(call);
        return dispatch.action == Action.SELECT && dispatch.owner.equals("net/minecraft/WorldVersion");
    }

    public boolean needsInvokeDynamic(InvokeDynamicInstruction i) {
        return deniedBootstrap(i) || lambdaSite(i) != null;
    }

    public boolean needs(CodeElement element) {
        if (fastNeeds(element)) return true;
        return switch (element) {
            case InvokeInstruction i -> needsInvoke(i);
            case InvokeDynamicInstruction i -> needsInvokeDynamic(i);
            default -> false;
        };
    }

    /**
     * H6 ("File streams" in docs/hotspot/sandbox.md): the superclass of the class this thread is
     * rewriting. In a direct subclass of a modelled JDK stream class, a constructor call on that
     * class may be the {@code super(...)} call, which must stay on the JDK class, so the pass
     * keeps that class's construction refused as before.
     */
    private static final ThreadLocal<String> SUPERCLASS = new ThreadLocal<>();
    /** Stage 1 (M13', m17): current class or {@code @MixinMerged} mixin owner for {@code Thread.<init>}. */
    private static final ThreadLocal<String> ORIGIN_CLASS = new ThreadLocal<>();

    public Pass forClass(ClassModel model) {
        SUPERCLASS.set(model.superclass().map(c -> c.asInternalName()).orElse(""));
        ORIGIN_CLASS.set(model.thisClass().asInternalName());
        return new Pass(model);
    }

    /** Stage 1 (m17): override the origin class for a {@code @MixinMerged} method body. */
    public static void setMethodOriginClass(String internalName) {
        ORIGIN_CLASS.set(internalName);
    }

    /** Stage 0 + Stage 1: ensure {@link #SUPERCLASS}, {@link #ORIGIN_CLASS} and scratch locals are always cleared. */
    public static void clearSuperclass() {
        SUPERCLASS.remove();
        ORIGIN_CLASS.remove();
        LoaderWatch.clearScratch();
    }

    /** Instance signatures from IMixinConfigPlugin, including inherited implementations. */
    public static boolean isMixinPluginCallback(String name, String desc) {
        return switch (name) {
            case "onLoad" -> desc.equals("(Ljava/lang/String;)V");
            case "getRefMapperConfig" -> desc.equals("()Ljava/lang/String;");
            case "shouldApplyMixin" -> desc.equals("(Ljava/lang/String;Ljava/lang/String;)Z");
            case "acceptTargets" -> desc.equals("(Ljava/util/Set;Ljava/util/Set;)V");
            case "preApply", "postApply" -> desc.equals(
                    "(Ljava/lang/String;Lorg/objectweb/asm/tree/ClassNode;Ljava/lang/String;"
                            + "Lorg/spongepowered/asm/mixin/extensibility/IMixinInfo;)V");
            case "getMixins" -> desc.equals("()Ljava/util/List;");
            default -> false;
        };
    }

    /** The modelled class standing for a construction of {@code owner} here, or null. */
    private static String swapped(String owner) {
        String swap = FileStreams.modelledClass(owner);
        return swap == null || owner.equals(SUPERCLASS.get()) ? null : swap;
    }

    public final class Pass {
        private final ClassModel model;
        private final ClassDesc owner;
        private final boolean isInterface;
        private final int majorVersion;
        private Set<String> names;
        private List<Forwarder> forwarders;

        private Pass(ClassModel model) {
            this.model = model;
            owner = model.thisClass().asSymbol();
            isInterface = (model.flags().flagsMask() & ClassFile.ACC_INTERFACE) != 0;
            majorVersion = model.majorVersion();
        }

        /**
         * Certify a javac x -> x.ordinal() adapter or a direct read of a private
         * final int on a final enum. Check the actual method after weaving and
         * leave every callback instruction unchanged. The bootstrap argument
         * carries this proof on rewrite cache hits too.
         */
        public String lambdaKind(InvokeDynamicInstruction site) {
            if (!site.name().equalsString("applyAsInt")
                    || !site.typeSymbol().descriptorString().equals("()Ljava/util/function/ToIntFunction;")
                    || site.bootstrapArgs().size() != 3
                    || !(site.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc target)
                    || !owner.equals(target.owner())) return "meta";
            boolean ordinal = target.kind() == DirectMethodHandleDesc.Kind.STATIC
                    && target.lookupDescriptor().equals("(Ljava/lang/Enum;)I");
            int enumFlags = ClassFile.ACC_FINAL | ClassFile.ACC_ENUM;
            if (!ordinal && (target.kind() != DirectMethodHandleDesc.Kind.VIRTUAL
                    || !target.lookupDescriptor().equals("()I")
                    || (model.flags().flagsMask() & enumFlags) != enumFlags
                    || !site.bootstrapArgs().get(0).equals(MethodTypeDesc.of(CD_int, CD_Object))
                    || !site.bootstrapArgs().get(2).equals(MethodTypeDesc.of(CD_int, owner)))) return "meta";
            int flags = ordinal ? ClassFile.ACC_PRIVATE | ClassFile.ACC_STATIC | ClassFile.ACC_SYNTHETIC
                    : ClassFile.ACC_PUBLIC;
            for (var method : model.methods()) {
                if (!method.methodName().equalsString(target.methodName())
                        || !method.methodType().equalsString(target.lookupDescriptor())) continue;
                if (method.flags().flagsMask() != flags
                        || !(method.code().orElse(null) instanceof java.lang.classfile.attribute.CodeAttribute code)
                        || code.codeLength() != 5 || !code.exceptionHandlers().isEmpty()) return "meta";
                int at = 0;
                String kind = "meta";
                for (var element : code) {
                    if (!(element instanceof java.lang.classfile.Instruction op)) continue;
                    if (needs(op)) return "meta";
                    switch (at++) {
                        case 0 -> { if (op.opcode() != Opcode.ALOAD_0) return "meta"; }
                        case 1 -> {
                            if (ordinal && op instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEVIRTUAL
                                    && call.owner().asInternalName().equals("java/lang/Enum")
                                    && call.name().equalsString("ordinal") && call.type().equalsString("()I")) {
                                kind = "metaOrdinal";
                            } else if (!ordinal && op instanceof FieldInstruction read && read.opcode() == Opcode.GETFIELD
                                    && read.owner().asSymbol().equals(owner) && read.type().equalsString("I")) {
                                for (var field : model.fields()) {
                                    if (field.fieldName().equalsString(read.name().stringValue())
                                            && field.fieldType().equalsString("I")
                                            && field.flags().flagsMask() == (ClassFile.ACC_PRIVATE | ClassFile.ACC_FINAL)
                                            && read.name().stringValue().length() <= 128) {
                                        kind = "metaIntField:" + read.name().stringValue();
                                        break;
                                    }
                                }
                            }
                        }
                        case 2 -> { if (op.opcode() != Opcode.IRETURN) return "meta"; }
                        default -> { return "meta"; }
                    }
                }
                return at == 3 ? kind : "meta";
            }
            return "meta";
        }

        /** The mod loader retains ownership of the LambdaMetafactory bootstrap and its keys. */
        public String lambda(InvokeDynamicInstruction i, List<ConstantDesc> args, String enumTargets) {
            Site site = lambdaSite(i);
            Casts casts = enumTargets == null ? deferredCasts(i) : null;
            if (site == null && enumTargets != null)
                site = new Site("java/lang/Class", "getEnumConstants", "()[Ljava/lang/Object;", Action.PASS, 0);
            // Every LambdaMetafactory / altMetafactory method reference (serializable, marker,
            // bridge, or mod functional interface) wraps watched targets in a forwarder.
            InvokeInstruction watched = watchedReference(i);
            boolean only = watched != null && site == null;
            if (only) {
                site = new Site(watched.owner().asInternalName(), watched.name().stringValue(),
                        watched.type().stringValue(), Action.PASS, 0);
            }
            if (site == null && casts == null) return "";
            if (names == null) {
                names = new HashSet<>();
                for (var m : model.methods()) names.add(m.methodName().stringValue());
            }
            if (forwarders == null) forwarders = new ArrayList<>();
            DirectMethodHandleDesc old = (DirectMethodHandleDesc) args.get(1);
            String name;
            int suffix = forwarders.size();
            do {
                name = FORWARDER_PREFIX + suffix++;
            } while (!names.add(name));
            MethodTypeDesc type = old.invocationType();
            // A static implementation's captured parameters must be exactly the call site's
            // captured types (LambdaMetafactory). A bound method reference such as
            // b::parallelStream captures the receiver as its static type (Bag) while the
            // handle's owner may be a supertype (Collection), so take the call site's types.
            MethodTypeDesc captured = i.typeSymbol();
            for (int p = 0; p < captured.parameterCount() && p < type.parameterCount(); p++) {
                type = type.changeParameterType(p, captured.parameterType(p));
            }
            if (casts != null) {
                // The proxy passes each argument as the erased method declares it, so it casts none.
                MethodTypeDesc erased = (MethodTypeDesc) args.get(0);
                MethodTypeDesc instantiated = (MethodTypeDesc) args.get(2);
                for (int p = 0; p < erased.parameterCount(); p++) {
                    type = type.changeParameterType(captured.parameterCount() + p, erased.parameterType(p));
                    instantiated = instantiated.changeParameterType(p, erased.parameterType(p));
                }
                args.set(2, instantiated);
            }
            forwarders.add(new Forwarder(name, type, site, ORIGIN_CLASS.get(), enumTargets, casts, watched, only));
            DirectMethodHandleDesc.Kind kind = isInterface ? DirectMethodHandleDesc.Kind.INTERFACE_STATIC
                    : DirectMethodHandleDesc.Kind.STATIC;
            args.set(1, MethodHandleDesc.ofMethod(kind, owner, name, type));
            String descriptor = old.owner().descriptorString();
            return descriptor.substring(1, descriptor.length() - 1)
                    + "#" + old.methodName() + old.lookupDescriptor();
        }

        /**
         * The casts a lambda's proxy makes to an interface a filtered mixin adds, when a forwarder
         * can make them instead, or null (docs/hotspot/mixin.md, "Observing an omitted interface").
         * Creating the lambda observes nothing: the proxy casts an argument only when it is called,
         * in a hidden class this pass never sees. A forwarder can check that value there, as this
         * pass checks a written cast.
         *
         * <p>Only for a body that is a static method of this class, reached through the plain
         * metafactory, where the interface appears in nothing but the arguments the proxy casts. A
         * captured value, a result, an array, the lambda's own interface, a bridge or marker, a
         * method reference to the interface and a primitive conversion (which the proxy would then
         * make before the casts, not among them) keep the check at creation.
         */
        private Casts deferredCasts(InvokeDynamicInstruction i) {
            if (!isLambda(i.bootstrapMethod()) || !i.bootstrapMethod().methodName().equals("metafactory")
                    || i.bootstrapArgs().size() != 3
                    || !(i.bootstrapArgs().get(0) instanceof MethodTypeDesc erased)
                    || !(i.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc body)
                    || !(i.bootstrapArgs().get(2) instanceof MethodTypeDesc instantiated)
                    || body.kind() != DirectMethodHandleDesc.Kind.STATIC
                            && body.kind() != DirectMethodHandleDesc.Kind.INTERFACE_STATIC
                    || !owner.equals(body.owner())) return null;
            MethodTypeDesc type = body.invocationType();
            int captured = i.typeSymbol().parameterCount();
            int count = erased.parameterCount();
            if (instantiated.parameterCount() != count || type.parameterCount() != captured + count
                    || filteredSignature(i.typeSymbol()) != null || filteredType(erased.returnType()) != null
                    || filteredType(instantiated.returnType()) != null
                    || filteredType(type.returnType()) != null) return null;
            for (int p = 0; p < captured; p++) {
                if (filteredType(type.parameterType(p)) != null) return null;
            }
            boolean[] checked = new boolean[count];
            boolean any = false;
            for (int p = 0; p < count; p++) {
                ClassDesc from = erased.parameterType(p);
                ClassDesc to = instantiated.parameterType(p);
                ClassDesc use = type.parameterType(captured + p);
                if (filteredType(from) != null) return null;
                if (from.equals(to) && to.equals(use)) continue;
                if (from.isPrimitive() || to.isPrimitive() || use.isPrimitive()) return null;
                checked[p] = filteredType(to) != null;
                if (checked[p] ? to.isArray() : filteredType(use) != null) return null;
                any |= checked[p];
            }
            return any && lambdaSite(i) == null ? new Casts(body, instantiated, captured, checked) : null;
        }

        /** The proxy's own casts, in its order, each checked one as {@code checkcast} is. */
        private static void castArguments(CodeBuilder code, Forwarder f) {
            Casts casts = f.casts;
            MethodTypeDesc body = casts.body.invocationType();
            for (int p = 0; p < f.type.parameterCount(); p++) {
                code.loadLocal(TypeKind.from(f.type.parameterType(p)), code.parameterSlot(p));
                int argument = p - casts.captured;
                if (argument < 0) continue;
                ClassDesc to = casts.instantiated.parameterType(argument);
                if (casts.checked[argument]) {
                    String name = to.descriptorString();
                    code.ldc(name.substring(1, name.length() - 1)).invokestatic(CARRIERS, "checkCast", CHECK_CAST);
                }
                if (!to.equals(f.type.parameterType(p))) code.checkcast(to);
                if (!to.equals(body.parameterType(p))) code.checkcast(body.parameterType(p));
            }
            code.invokestatic(casts.body.owner(), casts.body.methodName(), body, casts.body.isOwnerInterface());
            code.return_(TypeKind.from(f.type.returnType()));
        }

        public void finish(ClassBuilder builder) {
            // Review round 7: the class is done, so its superclass leaves this thread (a pass
            // that throws first is overwritten by the next `forClass`).
            try {
                forwarders(builder);
            } finally {
                SUPERCLASS.remove();
                LoaderWatch.clearScratch();
            }
        }

        private void forwarders(ClassBuilder builder) {
            if (forwarders == null || forwarders.isEmpty()) return;
            int access = isInterface && majorVersion < 53 ? ClassFile.ACC_PUBLIC : ClassFile.ACC_PRIVATE;
            for (Forwarder f : forwarders) {
                builder.withMethodBody(f.name, f.type,
                        access | ClassFile.ACC_STATIC | ClassFile.ACC_SYNTHETIC, code -> {
                    // A linked site with its instruction runs through `rewrite`, which looks itself.
                    if (f.watched != null && (f.casts != null || f.site.stringCall == null)) watchForwarder(code, f);
                    if (f.casts != null) {
                        castArguments(code, f);
                        return;
                    }
                    if (f.watchedOnly) {
                        forwardAsWritten(code, f);
                        return;
                    }
                    if (f.enumTargets != null) {
                        code.aload(code.parameterSlot(0)).ldc(f.enumTargets)
                                .invokestatic(ClassDesc.of("decaf.rt.sandbox.Tweaks"), "checkEnum",
                                        MethodTypeDesc.of(CD_void, CD_Class, CD_String));
                        if (f.site.action == Action.PASS) {
                            code.aload(code.parameterSlot(0)).invokevirtual(CD_Class, "getEnumConstants",
                                    MethodTypeDesc.of(CD_Object.arrayType())).areturn();
                            return;
                        }
                    }
                    if (f.site.action == Action.INIT) {
                        ClassDesc type = f.type.returnType();
                        code.new_(type).dup();
                        for (int i = 0; i < f.type.parameterCount(); i++) {
                            code.loadLocal(TypeKind.from(f.type.parameterType(i)), code.parameterSlot(i));
                        }
                        // finish() runs after the enclosing method's @MixinMerged origin was reset.
                        initialize(code, f.site, type, f.type.changeReturnType(CD_void), f.originClass);
                        code.areturn();
                        return;
                    }
                    if (f.site.name.equals("<init>") && f.site.action == Action.MODEL
                            && FileStreams.modelledClass(f.site.owner) != null) {
                        // H6: FileOutputStream::new and the like make a modelled stream.
                        ClassDesc swap = ClassDesc.ofInternalName(FileStreams.modelledClass(f.site.owner));
                        code.new_(swap).dup();
                        for (int i = 0; i < f.type.parameterCount(); i++) {
                            code.loadLocal(TypeKind.from(f.type.parameterType(i)), code.parameterSlot(i));
                        }
                        code.invokespecial(swap, "<init>", f.type.changeReturnType(CD_void));
                        code.areturn();
                        return;
                    }
                    if (f.site.name.equals("<init>")) {
                        refuse(code, f.site.key());
                        return;
                    }
                    if (f.site.action == Action.PASS && f.site.name.equals("getClass")) {
                        // `Object::getClass`: the stand-in streams' JDK class (lambdaSite).
                        code.loadLocal(TypeKind.REFERENCE, code.parameterSlot(0));
                        code.invokestatic(ClassDesc.of("decaf.rt.sandbox.FileStreams"), "classOf",
                                MethodTypeDesc.of(CD_Class, CD_Object));
                        code.areturn();
                        return;
                    }
                    for (int i = 0; i < f.type.parameterCount(); i++) {
                        code.loadLocal(TypeKind.from(f.type.parameterType(i)), code.parameterSlot(i));
                    }
                    if (f.site.stringCall != null) {
                        // Reuse the real call's policy, receiver dispatch and pre/post checks.
                        if (!rewrite(code, f.site.stringCall)) throw new AssertionError(f.site);
                    } else {
                        link(code, f.site, f.type);
                    }
                    code.return_(TypeKind.from(f.type.returnType()));
                });
            }
        }
    }

    static boolean explicitRun(String owner, String name, String desc) {
        return owner.equals("java/util/concurrent/CompletableFuture") && name.equals("runAsync")
                && desc.equals("(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;");
    }

    private void watchForwarder(CodeBuilder code, Forwarder f) {
        Watch watch = watched(f.watched);
        if (watch == null) return;
        boolean ctor = f.watched.name().equalsString("<init>");
        Opcode opcode = f.watched.opcode();
        LoaderWatch.checkParameters(code, f.type, watch.owner,
                watch.owner + "#" + f.watched.name().stringValue() + f.watched.type().stringValue(),
                ctor || opcode == Opcode.INVOKESTATIC,
                opcode == Opcode.INVOKEVIRTUAL || opcode == Opcode.INVOKEINTERFACE, watch.operands, watch.counted);
    }

    /** A forwarder that only looks: the reference's own call follows. */
    private static void forwardAsWritten(CodeBuilder code, Forwarder f) {
        InvokeInstruction call = f.watched;
        boolean ctor = call.name().equalsString("<init>");
        if (ctor) code.new_(call.owner().asSymbol()).dup();
        for (int p = 0; p < f.type.parameterCount(); p++) {
            code.loadLocal(TypeKind.from(f.type.parameterType(p)), code.parameterSlot(p));
        }
        code.with(call);
        // A factory may drop a result the interface does not return.
        if (ctor) code.areturn();
        else code.return_(TypeKind.from(f.type.returnType()));
    }

    /**
     * An immediate POP consumes this reference without observing it. Link the original
     * member through its normal COUNT or GUARD site, changing only the caller's stack
     * effect to void. Boundary checks the operands on every execution of the site.
     */
    public boolean discardRun(CodeBuilder code, InvokeInstruction call) {
        if (call.opcode() != Opcode.INVOKESTATIC || call.isInterface()
                || !explicitRun(call.owner().asInternalName(), call.name().stringValue(), call.type().stringValue())) {
            return false;
        }
        Site site = site(call);
        // A GUARD site stays guarded: on a real supervised pool the task runs, owned and
        // attributed, and only the future is dropped (ModThreads.futureCall). On any other
        // executor the guarded call keeps the counted omission and its refusal unless the
        // inline discard proof holds (Boundary.discardedRunCount); a COUNT site does the same.
        if (site.action != Action.COUNT && site.action != Action.GUARD) return false;
        link(code, site, call.typeSymbol().changeReturnType(CD_void));
        return true;
    }

    private static boolean handleConversion(InvokeInstruction i) {
        return i.opcode() == Opcode.INVOKEVIRTUAL && i.owner().asInternalName().equals("java/lang/invoke/MethodHandle")
                && (i.name().equalsString("invoke") || i.name().equalsString("asType")
                    || i.name().equalsString("invokeWithArguments") || i.name().equalsString("bindTo"));
    }

    private static boolean gameInterface(InvokeInstruction i) {
        return i.opcode() == Opcode.INVOKEINTERFACE && decaf.rt.GameMixins.added(i.owner().asInternalName());
    }

    private static String filteredArray(CodeElement element) {
        String name = switch (element) {
            case NewReferenceArrayInstruction a -> a.componentType().asInternalName();
            case NewMultiArrayInstruction a -> a.arrayType().asInternalName();
            case LoadConstantInstruction c when c.constantValue() instanceof ClassDesc t && t.isArray()
                    -> t.descriptorString();
            default -> null;
        };
        if (name == null) return null;
        String iface = DecafNames.element(name);
        return decaf.rt.GameMixins.added(iface) ? iface : null;
    }

    // Check before invokedynamic on each evaluation. Throwing from the bootstrap
    // itself would cache a linkage failure and lose attribution on later visits.
    private static String filteredType(ClassDesc type) {
        while (type.isArray()) type = type.componentType();
        if (type.isPrimitive()) return null;
        String name = type.descriptorString();
        String iface = name.substring(1, name.length() - 1);
        return decaf.rt.GameMixins.added(iface) ? iface : null;
    }

    private static String filteredSignature(MethodTypeDesc signature) {
        for (ClassDesc parameter : signature.parameterList()) {
            String iface = filteredType(parameter);
            if (iface != null) return iface;
        }
        return filteredType(signature.returnType());
    }

    private static String filteredLambda(InvokeDynamicInstruction site) {
        if (!isLambda(site.bootstrapMethod())) return null;
        String iface = filteredSignature(site.typeSymbol());
        if (iface != null) return iface;
        for (ConstantDesc argument : site.bootstrapArgs()) {
            iface = switch (argument) {
                case MethodTypeDesc type -> filteredSignature(type);
                case DirectMethodHandleDesc target -> filteredSignature(target.invocationType());
                case ClassDesc marker -> filteredType(marker);
                default -> null;
            };
            if (iface != null) return iface;
        }
        return null;
    }

    public boolean rewrite(CodeBuilder code, CodeElement element) {
        return rewrite(code, element, null);
    }

    /** {@code pass}, when given, links this element's lambda next ({@link Pass#lambda}). */
    public boolean rewrite(CodeBuilder code, CodeElement element, Pass pass) {
        if (categoryExtension(element)) return rewriteCategory(code, element, pass);
        if (!poiExtension(element)) return rewriteElement(code, element, pass);
        // WorldWeaver's interface on PoiType. The proven case leaves the shim as it is, and every
        // other value takes the ordinary path.
        Label normal = code.newLabel();
        Label done = code.newLabel();
        ClassDesc mixins = ClassDesc.of("decaf.rt.GameMixins");
        if (element instanceof InvokeInstruction) {
            code.dup2().invokestatic(mixins, "poiSetTag", MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object))
                    .ifeq(normal).pop2().goto_(done);
        } else {
            code.dup().invokestatic(mixins, "poiExtended", MethodTypeDesc.of(CD_boolean, CD_Object)).ifeq(normal);
            if (element instanceof TypeCheckInstruction t && t.opcode() == Opcode.INSTANCEOF) code.pop().iconst_1();
            code.goto_(done);
        }
        code.labelBinding(normal);
        if (!rewriteElement(code, element, pass)) code.with(element);
        code.labelBinding(done);
        return true;
    }

    /** A type test, a cast or {@code wover_setTag} that {@code GameMixins.poiExtended} may answer. */
    private static boolean poiExtension(CodeElement element) {
        String name = decaf.rt.GameMixins.POI_EXTENSION;
        return switch (element) {
            case TypeCheckInstruction t -> t.type().asInternalName().equals(name)
                    && decaf.rt.GameMixins.added(name);
            case InvokeInstruction i -> i.owner().asInternalName().equals(name) && gameInterface(i)
                    && i.name().equalsString("wover_setTag") && i.type().equalsString("(Lnet/minecraft/tags/TagKey;)V");
            default -> false;
        };
    }

    private static final String SPAWN_ENTRY =
            "me/wesley1808/servercore/common/config/data/mob_spawning/MobSpawnEntry";

    /** A type test, a cast or a call that {@code GameMixins.categoryExtended} may answer. */
    private static boolean categoryExtension(CodeElement element) {
        String name = decaf.rt.GameMixins.CATEGORY_EXTENSION;
        return switch (element) {
            case TypeCheckInstruction t -> t.type().asInternalName().equals(name)
                    && decaf.rt.GameMixins.added(name);
            case InvokeInstruction i -> i.owner().asInternalName().equals(name) && gameInterface(i)
                    && switch (i.name().stringValue()) {
                        case "servercore$getOriginalCapacity" -> i.type().equalsString("()I");
                        case "servercore$modifyCapacity" -> i.type().equalsString("(D)V");
                        case "servercore$modifySpawningConfig" -> i.type().equalsString("(L" + SPAWN_ENTRY + ";)V");
                        default -> false;
                    };
            default -> false;
        };
    }

    /**
     * ServerCore's interface on MobCategory. The proven case leaves the shim as it is and does what
     * the Mixin's method does. Every other value takes the ordinary path with the same stack.
     */
    private boolean rewriteCategory(CodeBuilder code, CodeElement element, Pass pass) {
        Label normal = code.newLabel();
        Label done = code.newLabel();
        ClassDesc mixins = ClassDesc.of("decaf.rt.GameMixins");
        MethodTypeDesc call = element instanceof InvokeInstruction i ? i.typeSymbol() : MethodTypeDesc.of(CD_void);
        int[] slots = spillArguments(code, call);
        code.dup().invokestatic(mixins, "categoryExtended", MethodTypeDesc.of(CD_boolean, CD_Object)).ifeq(normal);
        switch (element) {
            case InvokeInstruction i when i.name().equalsString("servercore$getOriginalCapacity") ->
                    code.invokestatic(mixins, "categoryCapacity", MethodTypeDesc.of(CD_int, CD_Object));
            case InvokeInstruction i when i.name().equalsString("servercore$modifyCapacity") ->
                    code.dload(slots[0])
                            .invokestatic(mixins, "categoryScale", MethodTypeDesc.of(CD_void, CD_Object, CD_double));
            case InvokeInstruction i -> {
                // The Mixin's own order: a getter of the entry that throws leaves the earlier stores.
                categoryStore(code, slots[0], "capacity", decaf.rt.GameMixins.CATEGORY_CAPACITY);
                categoryStore(code, slots[0], "despawnDistance", decaf.rt.GameMixins.CATEGORY_DESPAWN);
                categoryStore(code, slots[0], "spawnInterval", decaf.rt.GameMixins.CATEGORY_INTERVAL);
                code.pop();
            }
            case TypeCheckInstruction t when t.opcode() == Opcode.INSTANCEOF -> code.pop().iconst_1();
            default -> {}
        }
        code.goto_(done);
        code.labelBinding(normal);
        for (int p = 0; p < slots.length; p++) code.loadLocal(TypeKind.from(call.parameterType(p)), slots[p]);
        if (!rewriteElement(code, element, pass)) code.with(element);
        code.labelBinding(done);
        return true;
    }

    /** {@code field = entry.getter()}, where the constant is on the stack and stays there. */
    private void categoryStore(CodeBuilder code, int entry, String getter, int field) {
        code.dup().aload(entry);
        // The mod's own code: it goes through the same guards as a call the mod wrote.
        InvokeInstruction read = InvokeInstruction.of(Opcode.INVOKEINTERFACE, code.constantPool()
                .interfaceMethodRefEntry(ClassDesc.ofInternalName(SPAWN_ENTRY), getter, MethodTypeDesc.of(CD_int)));
        if (!rewriteElement(code, read, null)) code.with(read);
        code.loadConstant(field).invokestatic(ClassDesc.of("decaf.rt.GameMixins"), "categoryWrite",
                MethodTypeDesc.of(CD_void, CD_Object, CD_int, CD_int));
    }

    private boolean rewriteElement(CodeBuilder code, CodeElement element, Pass pass) {
        String filtered = element instanceof InvokeDynamicInstruction site ? filteredLambda(site) : filteredArray(element);
        if (filtered != null && !(pass != null && element instanceof InvokeDynamicInstruction site
                && pass.deferredCasts(site) != null)) {
            code.ldc(filtered).ldc(element instanceof InvokeDynamicInstruction ? "lambda" : "array")
                    .invokestatic(ClassDesc.of("decaf.rt.GameMixins"),
                            "requireWoven", MethodTypeDesc.of(CD_void, CD_String, CD_String));
        }
        // A caller compiled against an injected interface can use invokeinterface
        // without any preceding checkcast. Keep its actual verifier stack intact.
        if (element instanceof InvokeInstruction call && (gameInterface(call) || handleConversion(call))) {
            int[] slots = spillArguments(code, call.typeSymbol());
            ClassDesc guards = ClassDesc.of("decaf.rt.GameMixins");
            if (gameInterface(call)) {
                code.dup().ldc(call.owner().asInternalName()).invokestatic(guards,
                        "receiver", MethodTypeDesc.of(CD_void, CD_Object, CD_String));
            } else if (call.name().equalsString("invokeWithArguments")) {
                code.invokestatic(guards, "generic", MethodTypeDesc.of(CD_MethodHandle, CD_MethodHandle));
            } else if (call.name().equalsString("bindTo")) {
                code.dup().aload(slots[0]).invokestatic(guards, "bind", MethodTypeDesc.of(CD_void, CD_MethodHandle, CD_Object));
            } else {
                if (call.name().equalsString("invoke")) code.ldc(call.typeSymbol());
                else code.aload(slots[0]);
                code.invokestatic(guards, "adapt", MethodTypeDesc.of(CD_MethodHandle, CD_MethodHandle, CD_MethodType));
            }
            for (int p = 0; p < slots.length; p++)
                code.loadLocal(TypeKind.from(call.typeSymbol().parameterType(p)), slots[p]);
        }
        // H2: refuse a counted call's placeholder before mod code observes it without a call.
        boolean guarded = placeholderUse(element);
        if (guarded && guardPlaceholder(code, element)) return true;
        switch (element) {
            case InvokeInstruction i -> {
                Watch watch = watched(i);
                Site site = site(i);
                if (watch != null) LoaderWatch.check(code, i, watch.owner, watch.operands, watch.counted);
                // Both PASS and the selected/conditional library paths must guard the real
                // message before any argument can see a partially formatted builder.
                if (site.action == Action.PASS || site.action == Action.SELECT || site.action == Action.GUARD) {
                    guardLogCall(code, i);
                }
                if (site.action == Action.PASS) {
                    if (memoryPrinterConstructor(i)) {
                        memoryPrinter(code, i);
                        return true;
                    }
                    if (getClassCall(i)) {
                        // H6 ("File streams"): a stand-in stream reports the JDK class it stands for.
                        code.with(i);
                        code.invokestatic(ClassDesc.of("decaf.rt.sandbox.FileStreams"), "jdkClass",
                                MethodTypeDesc.of(CD_Class, CD_Class));
                        return true;
                    }
                    StringSink sink = stringSink(i);
                    boolean check = checkedStringResult(i);
                    // The loader still writes the call itself, after what `watch` put before it.
                    if (sink == null && !check) return false;
                    if (sink == null) code.with(i);
                    else emitStringSink(code, i, sink, site);
                    if (check) code.invokestatic(MOD_THREADS, "checkString", CHECK_STRING);
                    return true;
                }
                // A newly guarded Log4j implementation can turn the interface
                // into a SELECT site. Keep the output check around that dispatch.
                if (stringSink(i) == StringSink.LOG) {
                    emitStringSink(code, i, StringSink.LOG, site);
                } else if (site.action == Action.INIT) {
                    initialize(code, site, i.owner().asSymbol(), i.typeSymbol(), ORIGIN_CLASS.get());
                } else if (site.name.equals("<init>") && site.action == Action.MODEL
                        && swapped(site.owner) != null) {
                    // H6: the matching `new` made the modelled class (below); construct it.
                    code.invokespecial(ClassDesc.ofInternalName(swapped(site.owner)), "<init>", i.typeSymbol());
                } else if (site.name.equals("<init>")) {
                    // An uninitialized receiver may stay on the stack until athrow, but
                    // must never cross a method boundary as an argument.
                    refuse(code, site.key());
                } else {
                    MethodTypeDesc type = i.typeSymbol();
                    if (site.kind != 1) type = type.insertParameterTypes(0, i.owner().asSymbol());
                    if (site.kind == 0) nullGuard(code, i);
                    link(code, site, type);
                    if (checkedStringResult(i)) {
                        code.invokestatic(MOD_THREADS, "checkString", CHECK_STRING);
                    }
                }
                return true;
            }
            case TypeCheckInstruction t when executorCast(t) -> {
                code.invokestatic(BOUNDARY, "castExecutor", MethodTypeDesc.of(CD_Object, CD_Object));
                code.with(t);
                return true;
            }
            case FieldInstruction f when consoleField(f) -> {
                if (f.name().equalsString("err")) code.iconst_1();
                else code.iconst_0();
                code.invokestatic(BOUNDARY, "console", MethodTypeDesc.of(f.typeSymbol(), CD_boolean));
                return true;
            }
            case FieldInstruction f when deniedField(f) -> {
                refuse(code, f.owner().asInternalName() + "#" + f.name().stringValue()
                        + ":" + f.type().stringValue());
                return true;
            }
            case FieldInstruction f when guardedLibraryField(f) -> {
                code.invokedynamic(DynamicCallSiteDesc.of(LINK_FIELD, f.name().stringValue(),
                        MethodTypeDesc.of(f.typeSymbol()), f.owner().asSymbol()));
                return true;
            }
            case LoadConstantInstruction c when StandardSystemPropertyScan.constant(c.constantValue()) -> {
                // calls-r4 ruling 1: `StandardSystemProperty.class`, its array classes, or a
                // MethodType naming it would hand mod code the Class (getEnumConstants, ...).
                refuse(code, "class constant " + LibraryPolicy.STANDARD_SYSTEM_PROPERTY);
                return true;
            }
            case LoadConstantInstruction c when unsafeConstant(c.constantValue()) -> {
                refuse(code, "dynamic constant or direct method handle");
                return true;
            }
            case InvokeDynamicInstruction i when deniedBootstrap(i) -> {
                refuse(code, "bootstrap " + i.bootstrapMethod());
                return true;
            }
            case NewObjectInstruction n when swapped(n.className().asInternalName()) != null -> {
                code.new_(ClassDesc.ofInternalName(swapped(n.className().asInternalName())));
                return true;
            }
            default -> {
                if (guarded) code.with(element);
                return guarded;
            }
        }
    }

    private static boolean memoryPrinterConstructor(InvokeInstruction i) {
        if (!i.name().equalsString("<init>")) return false;
        String desc = i.type().stringValue();
        return switch (i.owner().asInternalName()) {
            case "java/io/PrintWriter" -> desc.equals("(Ljava/io/Writer;)V") || desc.equals("(Ljava/io/Writer;Z)V");
            case "java/io/PrintStream" -> desc.equals("(Ljava/io/OutputStream;)V") || desc.equals("(Ljava/io/OutputStream;Z)V");
            default -> false;
        };
    }

    /** Preserve the original constructor and remember the output it wraps. */
    private static void memoryPrinter(CodeBuilder code, InvokeInstruction i) {
        int flush = i.type().stringValue().endsWith("Z)V") ? code.allocateLocal(TypeKind.INT) : -1;
        if (flush >= 0) code.istore(flush);
        int sink = code.allocateLocal(TypeKind.REFERENCE);
        code.astore(sink);
        code.dup();
        code.aload(sink);
        if (flush >= 0) code.iload(flush);
        code.with(i);
        code.aload(sink);
        code.invokestatic(BOUNDARY, "memoryPrinter", MethodTypeDesc.of(CD_void, CD_Object, CD_Object));
    }

    // ---- H2: placeholder guard (docs/hotspot/bridge.md, "Placeholders") ----------------------

    private static final ClassDesc PLACEHOLDERS = ClassDesc.of("decaf.rt.Placeholders");
    private static final ClassDesc CARRIERS = ClassDesc.of("decaf.rt.Carriers");
    private static final ClassDesc UNKNOWN_CLASS_CARRIER = ClassDesc.of("decaf.rt.UnknownClassCarrier");
    private static final MethodTypeDesc CHECKED = MethodTypeDesc.of(CD_Object, CD_Object, CD_String);
    private static final MethodTypeDesc SAME = MethodTypeDesc.of(CD_boolean, CD_Object, CD_Object);
    private static final MethodTypeDesc CHECK = MethodTypeDesc.of(CD_void, CD_Object, CD_String);
    private static final MethodTypeDesc STORE = MethodTypeDesc.of(CD_void, CD_Object.arrayType(), CD_int, CD_Object);
    private static final MethodTypeDesc ARRAYCOPY = MethodTypeDesc.of(CD_void, CD_Object, CD_int, CD_Object, CD_int, CD_int);
    private static final MethodTypeDesc UNKNOWN_INSTANCE_OF = MethodTypeDesc.of(CD_boolean, CD_Object, CD_String);
    private static final MethodTypeDesc CHECK_CAST = MethodTypeDesc.of(CD_Object, CD_Object, CD_String);
    private static final MethodTypeDesc CHECK_GET_CLASS = MethodTypeDesc.of(CD_void, CD_Object);
    private static final MethodTypeDesc CLASS_IS_INSTANCE = MethodTypeDesc.of(CD_boolean, CD_Class, CD_Object);
    private static final MethodTypeDesc CLASS_CAST = MethodTypeDesc.of(CD_Object, CD_Class, CD_Object);
    /**
     * {@code -Ddecaf.placeholders.unguarded=true} leaves the guard out, only to measure what
     * it costs. Read once, before any mod class loads (and H6 refuses a mod's
     * {@code System.setProperty}). Part of {@link RewriteCache}'s version.
     */
    static final boolean GUARDED = !Boolean.getBoolean("decaf.placeholders.unguarded");

    /**
     * The instructions that observe a reference without calling a method it can override, so
     * a placeholder (a counted call's answer, #705) cannot refuse them itself:
     * {@code instanceof}, {@code checkcast}, {@code monitorenter}, the null checks, reference
     * {@code ==} and {@code aastore}; {@code Object}'s methods (a final shim placeholder
     * inherits them, and none can override {@code getClass}); the JDK calls in
     * {@link #CHECKED_CALLS} and {@code System.arraycopy}; and the concatenation and type
     * switch bootstraps. The interpreter refuses each of them on an unknown value
     * (docs/hotspot/bridge.md, "The load-time guard").
     */
    private static boolean placeholderUse(CodeElement element) {
        return GUARDED && switch (element) {
            case TypeCheckInstruction t -> true;
            case MonitorInstruction m -> m.opcode() == Opcode.MONITORENTER;
            case BranchInstruction b -> switch (b.opcode()) {
                case IFNULL, IFNONNULL, IF_ACMPEQ, IF_ACMPNE -> true;
                default -> false;
            };
            // Review round: the typed store, the calls that observe an operand without asking
            // it, and the bootstraps that do (concatenation, a pattern switch's selector).
            case ArrayStoreInstruction a -> a.opcode() == Opcode.AASTORE;
            case InvokeInstruction i -> checkedOperands(i) != 0 || arraycopy(i)
                    || classIsInstance(i) || classCast(i);
            case InvokeDynamicInstruction i -> guardedBootstrap(i) != null;
            default -> false;
        };
    }

    /** {@code getClass()} through any owner, which {@link FileStreams#jdkClass} answers for a stand-in. */
    private static boolean getClassCall(InvokeInstruction i) {
        return (i.opcode() == Opcode.INVOKEVIRTUAL || i.opcode() == Opcode.INVOKEINTERFACE)
                && i.name().equalsString("getClass") && i.type().equalsString("()Ljava/lang/Class;");
    }

    /**
     * Stage 1 (M11'/M20): calls returning a {@code String} that can expose {@code Thread#toString()}
     * directly or through containers/formatters, post-checked by {@link ModThreads#checkString}.
     */
    private static boolean checkedStringResult(InvokeInstruction i) {
        var name = i.name();
        var type = i.type();
        if ((name.equalsString("toString") || name.equalsString("getMessage")
                || name.equalsString("getLocalizedMessage")) && type.equalsString("()Ljava/lang/String;")
                && i.opcode() != Opcode.INVOKESTATIC) {
            return true;
        }
        String desc = type.stringValue();
        if (!desc.endsWith(")Ljava/lang/String;")) return false;
        // javac may name a local subclass even for Format's final one-argument method.
        if (name.equalsString("format") && (desc.equals("(Ljava/lang/Object;)Ljava/lang/String;")
                || desc.equals("(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;"))) return true;
        String owner = i.owner().asInternalName();
        return switch (owner) {
            case "java/lang/String" ->
                    (name.equalsString("valueOf") && desc.equals("(Ljava/lang/Object;)Ljava/lang/String;"))
                            || name.equalsString("format") || name.equalsString("formatted");
            case "java/util/Objects" -> name.equalsString("toString");
            case "java/util/Arrays" -> name.equalsString("toString") || name.equalsString("deepToString");
            case "java/text/MessageFormat", "java/text/Format" -> name.equalsString("format");
            case "org/slf4j/helpers/MessageFormatter" -> true;
            case "org/slf4j/helpers/FormattingTuple" -> name.equalsString("getMessage");
            case "org/apache/logging/log4j/message/ParameterizedMessage" ->
                    name.equalsString("getFormattedMessage") || name.equalsString("format")
                            || name.equalsString("deepToString");
            case "com/mojang/logging/LogQueues" -> name.equalsString("getNextLogEvent");
            // Message, its subinterfaces and concrete implementations all expose this getter.
            default -> name.equalsString("getFormattedMessage") && desc.equals("()Ljava/lang/String;");
        };
    }

    private enum StringSink { OBJECT, JOIN, PRINT, FORMAT, PRINT_FORMAT, MESSAGE, LOG }

    private static StringSink stringSink(InvokeInstruction i) {
        String owner = i.owner().asInternalName();
        String desc = i.type().stringValue();
        String name = i.name().stringValue();
        if ((owner.equals("java/lang/String") && (name.equals("format") || name.equals("formatted"))
                || owner.equals("java/util/Formatter") && name.equals("format"))
                && desc.contains("[Ljava/lang/Object;)")) return StringSink.FORMAT;
        if (i.opcode() == Opcode.INVOKESTATIC) return null;
        if (owner.equals("java/lang/StringBuilder") || owner.equals("java/lang/StringBuffer")) {
            return name.equals("append") && desc.startsWith("(Ljava/lang/Object;)")
                    || name.equals("insert") && desc.startsWith("(ILjava/lang/Object;)")
                    ? StringSink.OBJECT : null;
        }
        if (owner.equals("java/util/StringJoiner") && name.equals("add")
                && desc.equals("(Ljava/lang/CharSequence;)Ljava/util/StringJoiner;")) {
            return StringSink.JOIN;
        }
        // Any static owner, including an inherited method through a mod class or interface.
        // ModThreads only substitutes arguments when the JDK actually handles the call.
        if ((name.equals("print") || name.equals("println")) && desc.equals("(Ljava/lang/Object;)V")) {
            return StringSink.PRINT;
        }
        if ((name.equals("format") || name.equals("printf"))
                && (desc.startsWith("(Ljava/lang/String;[Ljava/lang/Object;)")
                    || desc.startsWith("(Ljava/util/Locale;Ljava/lang/String;[Ljava/lang/Object;)"))
                && (desc.endsWith(")Ljava/io/PrintWriter;") || desc.endsWith(")Ljava/io/PrintStream;"))) {
            return StringSink.PRINT_FORMAT;
        }
        if (name.equals("format") && (desc.equals("([Ljava/lang/Object;Ljava/lang/StringBuffer;Ljava/text/FieldPosition;)Ljava/lang/StringBuffer;")
                    || desc.equals("(Ljava/lang/Object;Ljava/lang/StringBuffer;Ljava/text/FieldPosition;)Ljava/lang/StringBuffer;"))) {
            return StringSink.MESSAGE;
        }
        if (name.equals("formatTo") && desc.equals("(Ljava/lang/StringBuilder;)V")) return StringSink.LOG;
        return null;
    }

    private static void guardLogCall(CodeBuilder code, InvokeInstruction i) {
        if (i.opcode() != Opcode.INVOKESTATIC && i.name().equalsString("getFormattedMessage")
                && i.type().equalsString("()Ljava/lang/String;")) {
            code.dup();
            if (i.opcode() == Opcode.INVOKESPECIAL) code.ldc(i.owner().asSymbol());
            else code.aconst_null();
            code.ldc("getFormattedMessage").invokestatic(MOD_THREADS, "checkLogMessage",
                    MethodTypeDesc.of(CD_void, CD_Object, CD_Class, CD_String));
        } else if (i.opcode() == Opcode.INVOKESTATIC && i.name().equalsString("format")
                && i.owner().asInternalName().equals("org/apache/logging/log4j/message/ParameterizedMessage")
                && i.type().equalsString("(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;")) {
            code.dup().invokestatic(MOD_THREADS, "checkLogArguments", MethodTypeDesc.of(CD_void, OBJECTS));
        }
    }

    private static void unpackFormat(CodeBuilder code) {
        code.dup().invokevirtual(FORMAT_CALL, "pattern", MethodTypeDesc.of(CD_String));
        code.swap().invokevirtual(FORMAT_CALL, "arguments", MethodTypeDesc.of(OBJECTS));
    }

    private static void emitStringSink(CodeBuilder code, InvokeInstruction i, StringSink sink, Site site) {
        switch (sink) {
            case OBJECT -> code.invokestatic(MOD_THREADS, "checkedText", MethodTypeDesc.of(CD_Object, CD_Object));
            case JOIN -> {
                ClassDesc owner = i.owner().asSymbol();
                code.invokestatic(MOD_THREADS, "join", MethodTypeDesc.of(owner, owner, ClassDesc.of("java.lang.CharSequence")));
                return;
            }
            case FORMAT -> {
                // The last two operands are the pattern and Object[], even for String.formatted.
                code.invokestatic(MOD_THREADS, "formatArguments", MethodTypeDesc.of(FORMAT_CALL, CD_String, OBJECTS));
                unpackFormat(code);
            }
            case PRINT, PRINT_FORMAT -> {
                // Keep the original invocation (including invokespecial). Save its operands
                // while deciding whether the selected implementation needs a conversion guard.
                int count = i.typeSymbol().parameterCount();
                int[] slots = new int[count];
                for (int p = count - 1; p >= 0; p--) {
                    slots[p] = code.allocateLocal(TypeKind.REFERENCE);
                    code.astore(slots[p]);
                }
                code.dup().aload(slots[count - 1]);
                if (sink == StringSink.PRINT_FORMAT) code.aload(slots[count - 2]);
                if (i.opcode() == Opcode.INVOKESPECIAL) code.ldc(i.owner().asSymbol());
                else code.aconst_null();
                code.ldc(i.name().stringValue());
                if (sink == StringSink.PRINT) {
                    code.invokestatic(MOD_THREADS, "printArgument",
                            MethodTypeDesc.of(CD_Object, CD_Object, CD_Object, CD_Class, CD_String));
                } else {
                    if (count == 3) code.iconst_1();
                    else code.iconst_0();
                    code.invokestatic(MOD_THREADS, "printArguments",
                            MethodTypeDesc.of(FORMAT_CALL, CD_Object, OBJECTS, CD_String, CD_Class, CD_String, CD_boolean));
                    unpackFormat(code);
                    code.astore(slots[count - 1]).astore(slots[count - 2]);
                }
                if (sink == StringSink.PRINT) code.astore(slots[count - 1]);
                for (int slot : slots) code.aload(slot);
            }
            case MESSAGE -> {
                // Keep the symbolic owner and original dispatch. The runtime handles a
                // MessageFormat reached through its subclass or a mod interface, leaving
                // unrelated formatters with the same descriptor completely untouched.
                int pos = code.allocateLocal(TypeKind.REFERENCE);
                int out = code.allocateLocal(TypeKind.REFERENCE);
                code.astore(pos).astore(out).dup2().aload(out).aload(pos);
                code.invokestatic(MOD_THREADS, "messageArguments", MethodTypeDesc.of(CD_Object,
                        CD_Object, CD_Object, ClassDesc.of("java.lang.StringBuffer"), ClassDesc.of("java.text.FieldPosition")));
                code.swap().pop();
                if (i.typeSymbol().parameterType(0).equals(OBJECTS)) code.checkcast(OBJECTS);
                code.aload(out).aload(pos);
            }
            case LOG -> {
                ClassDesc builder = ClassDesc.of("java.lang.StringBuilder");
                int out = code.allocateLocal(TypeKind.REFERENCE);
                int start = code.allocateLocal(TypeKind.INT);
                code.dup().astore(out).dup2();
                if (i.opcode() == Opcode.INVOKESPECIAL) code.ldc(i.owner().asSymbol());
                else code.aconst_null();
                code.invokestatic(MOD_THREADS, "startLog", MethodTypeDesc.of(CD_int, CD_Object, builder, CD_Class));
                code.istore(start);
                if (site.action == Action.PASS) code.with(i);
                else {
                    if (site.kind == 0) nullGuard(code, i);
                    link(code, site, i.typeSymbol().insertParameterTypes(0, i.owner().asSymbol()));
                }
                code.aload(out).iload(start).invokestatic(MOD_THREADS, "finishLog",
                        MethodTypeDesc.of(CD_void, builder, CD_int));
                return;
            }
        }
        code.with(i);
    }

    /** {@code getClass}, {@code toString}, {@code hashCode} and {@code equals} through any owner. */
    private static boolean objectCall(InvokeInstruction i) {
        Opcode op = i.opcode();
        if (op != Opcode.INVOKEVIRTUAL && op != Opcode.INVOKEINTERFACE) return false;
        var name = i.name();
        var type = i.type();
        return name.equalsString("getClass") && type.equalsString("()Ljava/lang/Class;")
                || name.equalsString("toString") && type.equalsString("()Ljava/lang/String;")
                || name.equalsString("hashCode") && type.equalsString("()I")
                || name.equalsString("equals") && type.equalsString("(Ljava/lang/Object;)Z");
    }

    /**
     * How many of a call's top operands the guard checks: 1 (the top), 2 (the one under it,
     * then the top), -2 (only the one under the top), or 0. Strict allow-list matching the
     * exact 13 JDK calls (plus {@link #objectCall}) without per-call string concatenation.
     */
    private static int checkedOperands(InvokeInstruction i) {
        if (objectCall(i)) return i.name().equalsString("equals") ? 2 : 1;
        if (i.opcode() == Opcode.INVOKESPECIAL) return 0;
        String owner = i.owner().asInternalName();
        return switch (owner) {
            case "java/lang/System" ->
                    i.name().equalsString("identityHashCode") && i.type().equalsString("(Ljava/lang/Object;)I") ? 1 : 0;
            case "java/util/Objects" -> {
                var name = i.name();
                var type = i.type();
                if (name.equalsString("requireNonNull")) {
                    if (type.equalsString("(Ljava/lang/Object;)Ljava/lang/Object;")) yield 1;
                    if (type.equalsString("(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;")
                            || type.equalsString("(Ljava/lang/Object;Ljava/util/function/Supplier;)Ljava/lang/Object;")) {
                        yield -2;
                    }
                    yield 0;
                }
                if (name.equalsString("equals") && type.equalsString("(Ljava/lang/Object;Ljava/lang/Object;)Z")) yield 2;
                if ((name.equalsString("isNull") || name.equalsString("nonNull"))
                        && type.equalsString("(Ljava/lang/Object;)Z")) yield 1;
                if (name.equalsString("hashCode") && type.equalsString("(Ljava/lang/Object;)I")) yield 1;
                if (name.equalsString("toString")) {
                    if (type.equalsString("(Ljava/lang/Object;)Ljava/lang/String;")) yield 1;
                    if (type.equalsString("(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/String;")) yield -2;
                }
                yield 0;
            }
            case "java/lang/String" ->
                    i.name().equalsString("valueOf") && i.type().equalsString("(Ljava/lang/Object;)Ljava/lang/String;") ? 1 : 0;
            case "java/lang/StringBuilder" ->
                    i.name().equalsString("append") && i.type().equalsString("(Ljava/lang/Object;)Ljava/lang/StringBuilder;") ? 1 : 0;
            case "java/lang/StringBuffer" ->
                    i.name().equalsString("append") && i.type().equalsString("(Ljava/lang/Object;)Ljava/lang/StringBuffer;") ? 1 : 0;
            default -> 0;
        };
    }

    private static boolean arraycopy(InvokeInstruction i) {
        return i.opcode() == Opcode.INVOKESTATIC
                && i.name().equalsString("arraycopy")
                && i.owner().asInternalName().equals("java/lang/System")
                && i.type().equalsString("(Ljava/lang/Object;ILjava/lang/Object;II)V");
    }

    private static boolean classIsInstance(InvokeInstruction i) {
        return i.opcode() == Opcode.INVOKEVIRTUAL
                && i.name().equalsString("isInstance")
                && i.owner().asInternalName().equals("java/lang/Class")
                && i.type().equalsString("(Ljava/lang/Object;)Z");
    }

    private static boolean classCast(InvokeInstruction i) {
        return i.opcode() == Opcode.INVOKEVIRTUAL
                && i.name().equalsString("cast")
                && i.owner().asInternalName().equals("java/lang/Class")
                && i.type().equalsString("(Ljava/lang/Object;)Ljava/lang/Object;");
    }

    /**
     * {@code Placeholders}' bootstrap standing for an allowed concatenation or type switch
     * bootstrap, or null. A denied bootstrap is left to {@link #deniedBootstrap}'s refusal.
     */
    private static String guardedBootstrap(InvokeDynamicInstruction i) {
        DirectMethodHandleDesc b = i.bootstrapMethod();
        String owner = b.owner().descriptorString(), name = b.methodName();
        boolean concat = owner.equals("Ljava/lang/invoke/StringConcatFactory;")
                && (name.equals("makeConcat") || name.equals("makeConcatWithConstants"));
        boolean typeSwitch = owner.equals("Ljava/lang/runtime/SwitchBootstraps;") && name.equals("typeSwitch");
        boolean recordObj = owner.equals("Ljava/lang/runtime/ObjectMethods;") && name.equals("bootstrap");
        boolean recordToString = recordObj && i.name().equalsString("toString");
        boolean recordEquals = recordObj && i.name().equalsString("equals");
        if (!(concat || typeSwitch || recordToString || recordEquals) || deniedBootstrap(i)) return null;
        return recordToString ? "recordToString" : recordEquals ? "recordEquals" : name;
    }

    /**
     * Emits the guard. A reference comparison is replaced whole
     * ({@code Placeholders.same}, then {@code ifne}/{@code ifeq} to the same target) and
     * this answers true. Otherwise {@code operand -> Placeholders.checked(operand, site)} is
     * emitted, the caller emits the original instruction, and this answers false.
     */
    private static boolean guardPlaceholder(CodeBuilder code, CodeElement element) {
        if (element instanceof BranchInstruction b
                && (b.opcode() == Opcode.IF_ACMPEQ || b.opcode() == Opcode.IF_ACMPNE)) {
            code.invokestatic(PLACEHOLDERS, "same", SAME);
            code.branch(b.opcode() == Opcode.IF_ACMPEQ ? Opcode.IFNE : Opcode.IFEQ, b.target());
            return true;
        }
        if (element instanceof ArrayStoreInstruction) {
            code.invokestatic(PLACEHOLDERS, "store", STORE);
            return true;
        }
        if (element instanceof InvokeInstruction i) {
            if (arraycopy(i)) {
                code.invokestatic(PLACEHOLDERS, "arraycopy", ARRAYCOPY);
                return true;
            }
            if (classIsInstance(i)) {
                code.invokestatic(CARRIERS, "classIsInstance", CLASS_IS_INSTANCE);
                return true;
            }
            if (classCast(i)) {
                code.invokestatic(CARRIERS, "classCast", CLASS_CAST);
                return true;
            }
            if (objectCall(i) && i.name().equalsString("getClass")) {
                code.dup().invokestatic(CARRIERS, "checkGetClass", CHECK_GET_CLASS);
                return false;
            }
            // Check copies of the operands, then let the call (or H6's site for it) run.
            String site = objectCall(i) ? "java/lang/Object#" + i.name().stringValue() + i.type().stringValue()
                    : i.owner().asInternalName() + "#" + i.name().stringValue() + i.type().stringValue();
            int operands = checkedOperands(i);
            if (operands != 1) {
                // The one under the top first, as the interpreter names a receiver first.
                code.swap().dup().ldc(site).invokestatic(PLACEHOLDERS, "check", CHECK).swap();
            }
            if (operands == 1 || operands == 2) {
                code.dup().ldc(site).invokestatic(PLACEHOLDERS, "check", CHECK);
            }
            return false;
        }
        if (element instanceof InvokeDynamicInstruction i) {
            DirectMethodHandleDesc original = i.bootstrapMethod();
            DirectMethodHandleDesc bootstrap = MethodHandleDesc.ofMethod(DirectMethodHandleDesc.Kind.STATIC,
                    PLACEHOLDERS, guardedBootstrap(i), original.invocationType());
            code.invokedynamic(DynamicCallSiteDesc.of(bootstrap, i.name().stringValue(), i.typeSymbol(),
                    i.bootstrapArgs().toArray(ConstantDesc[]::new)));
            return true;
        }
        if (element instanceof TypeCheckInstruction t) {
            String target = t.type().asInternalName();
            if (t.opcode() == Opcode.INSTANCEOF) {
                var normal = code.newLabel();
                var done = code.newLabel();
                code.dup()
                    .instanceOf(UNKNOWN_CLASS_CARRIER)
                    .ifeq(normal)
                    .ldc(target)
                    .invokestatic(CARRIERS, "unknownInstanceOf", UNKNOWN_INSTANCE_OF)
                    .goto_(done)
                    .labelBinding(normal)
                    .ldc(target)
                    .invokestatic(CARRIERS, "checkInstanceOf", CHECK_CAST)
                    .with(t)
                    .labelBinding(done);
                return true;
            }
            code.ldc(target).invokestatic(CARRIERS, "checkCast", CHECK_CAST);
            return false;
        }
        code.ldc(switch (element) {
            case BranchInstruction b -> b.opcode() == Opcode.IFNULL ? "ifnull" : "ifnonnull";
            default -> "monitorenter";
        });
        code.invokestatic(PLACEHOLDERS, "checked", CHECKED);
        return false;
    }

    private record Site(String owner, String name, String descriptor, Action action, int kind,
                        InvokeInstruction stringCall) {
        Site(String owner, String name, String descriptor, Action action, int kind) {
            this(owner, name, descriptor, action, kind, null);
        }
        String key() { return owner + "#" + name + descriptor; }
    }

    private record Forwarder(String name, MethodTypeDesc type, Site site, String originClass, String enumTargets,
                             Casts casts, InvokeInstruction watched, boolean watchedOnly) {}

    /** {@link Pass#deferredCasts}: the lambda's body, the types its proxy casts to, and which are checked. */
    private record Casts(DirectMethodHandleDesc body, MethodTypeDesc instantiated, int captured,
                         boolean[] checked) {}

    private static int[] spillArguments(CodeBuilder code, MethodTypeDesc type) {
        int count = type.parameterCount();
        int[] slots = new int[count];
        for (int p = count - 1; p >= 0; p--) {
            TypeKind kind = TypeKind.from(type.parameterType(p));
            slots[p] = code.allocateLocal(kind);
            code.storeLocal(kind, slots[p]);
        }
        return slots;
    }

    /**
     * A null receiver at a virtual or interface site the boundary links must raise the JVM's own
     * {@code NullPointerException} at the call, with the helpful message unsandboxed code gets
     * ({@code Cannot invoke "Owner.name()" because "<local4>" is null}). The message names the
     * instruction that faulted and where its receiver came from, so the original instruction
     * itself runs, on that receiver, only when the receiver is null: the JVM throws before it
     * selects any method, so no gated code runs. The arguments wait in fresh locals meanwhile.
     */
    private static void nullGuard(CodeBuilder code, InvokeInstruction i) {
        MethodTypeDesc type = i.typeSymbol();
        int count = type.parameterCount();
        int[] slots = spillArguments(code, type);
        Label present = code.newLabel();
        code.dup();
        code.ifnonnull(present);
        for (int p = 0; p < count; p++) code.loadLocal(TypeKind.from(type.parameterType(p)), slots[p]);
        code.with(i);
        // Not reached: the call above threw. The verifier still needs this path to end.
        code.aconst_null();
        code.athrow();
        code.labelBinding(present);
        for (int p = 0; p < count; p++) code.loadLocal(TypeKind.from(type.parameterType(p)), slots[p]);
    }

    private static void link(CodeBuilder code, Site site, MethodTypeDesc type) {
        code.invokedynamic(DynamicCallSiteDesc.of(LINK, "sandbox", type, site.owner, site.name,
                site.descriptor, site.action.ordinal(), site.kind));
    }

    /**
     * An INIT site: the receiver (uninitialized, from {@code new} or a constructor's own
     * {@code this}) and {@code ctor}'s arguments are on the stack.
     */
    private static void initialize(CodeBuilder code, Site site, ClassDesc type, MethodTypeDesc ctor,
            String originCls) {
        if (LibraryPolicy.library(site.owner)) {
            // Inline-only library guard. The uninitialized receiver stays on the stack.
            code.ldc(site.key());
            code.invokestatic(BOUNDARY, "checkInlineConstructor", MethodTypeDesc.of(CD_void, CD_String));
            if (site.owner.equals("org/objectweb/asm/ClassWriter")) {
                int[] slots = spillArguments(code, ctor);
                code.dup();
                for (int p = 0; p < slots.length; p++) {
                    code.loadLocal(TypeKind.from(ctor.parameterType(p)), slots[p]);
                }
                code.invokespecial(type, "<init>", ctor);
                code.iload(slots[slots.length - 1]);
                code.invokestatic(BOUNDARY, "checkClassWriter", MethodTypeDesc.of(CD_void, CD_Object, CD_int));
                return;
            }
            boolean gson = GameGson.made(site.owner, site.name, site.descriptor);
            if (gson) code.dup();
            code.invokespecial(type, "<init>", ctor);
            // Keep the inline constructor guard above for direct calls and constructor
            // references. Filter each initialized default Gson before the caller gets it.
            if (gson) code.invokestatic(BOUNDARY, "madeGson", MethodTypeDesc.of(CD_void, CD_Object));
            return;
        }
        if (site.owner.equals("java/net/URL")) {
            // new URL(spec) is new URL(null, spec, null), so only the handler can differ.
            var handler = ClassDesc.of("java.net.URLStreamHandler");
            code.aconst_null().swap().dup().invokestatic(BOUNDARY, "urlHandler", MethodTypeDesc.of(handler, CD_String));
            code.invokespecial(type, "<init>", MethodTypeDesc.of(CD_void, type, CD_String, handler));
            return;
        }
        if (site.owner.equals("java/net/ServerSocket")) {
            refuseSuper(code, site);
            code.dup().invokestatic(BOUNDARY, "checkEphemeralPort", MethodTypeDesc.of(CD_void, CD_int));
            code.invokespecial(type, "<init>", ctor);
            return;
        }
        if (site.owner.equals("java/security/SecureRandom")) {
            refuseSuper(code, site);
            code.ldc(site.key()).invokestatic(BOUNDARY, "randomSource", MethodTypeDesc.of(CD_void, CD_String));
            code.invokespecial(type, "<init>", ctor);
            return;
        }
        if (site.owner.equals("java/net/DatagramSocket")) {
            refuseSuper(code, site);
            code.invokestatic(BOUNDARY, "checkOfflineSocket", MethodTypeDesc.of(CD_void));
            code.invokespecial(type, "<init>", ctor);
            return;
        }
        if (site.owner.equals("java/util/Timer")) {
            // A Timer starts its worker inside <init>. Check the daemon
            // argument before the JDK sees it, including constructor refs.
            int daemon = code.allocateLocal(TypeKind.INT);
            int name = code.allocateLocal(TypeKind.REFERENCE);
            code.istore(daemon).astore(name);
            if (site.owner.equals(SUPERCLASS.get())) code.iconst_0();
            else code.iload(daemon);
            code.invokestatic(MOD_THREADS, "beforeTimer", MethodTypeDesc.of(CD_void, CD_boolean));
            code.dup().aload(name).iload(daemon).invokespecial(type, "<init>", ctor);
            code.invokestatic(MOD_THREADS, "registerTimer", MethodTypeDesc.of(CD_void, type));
            return;
        }
        boolean pool = site.owner.equals("java/util/concurrent/ThreadPoolExecutor")
                || site.owner.equals("java/util/concurrent/ScheduledThreadPoolExecutor");
        if (pool || site.owner.equals("java/lang/Thread")) {
            // Stage 1 (B2'a, B4, M13', m1, m8): construct as written, then record logical
            // daemon inheritance, explicit-name bit, and ThreadTag via ModThreads.
            int[] slots = new int[ctor.parameterCount()];
            for (int p = slots.length - 1; p >= 0; p--) {
                TypeKind kind = TypeKind.from(ctor.parameterType(p));
                slots[p] = code.allocateLocal(kind);
                code.storeLocal(kind, slots[p]);
            }
            code.dup();
            for (int p = 0; p < slots.length; p++) {
                code.loadLocal(TypeKind.from(ctor.parameterType(p)), slots[p]);
            }
            code.invokespecial(type, "<init>", ctor);
            if (pool) {
                code.invokestatic(MOD_THREADS, "onPoolConstruct", MethodTypeDesc.of(CD_void, ClassDesc.of("java.util.concurrent.ThreadPoolExecutor")));
                return;
            }
            code.ldc(originCls == null ? "" : originCls);
            boolean named = ctor.descriptorString().contains("Ljava/lang/String;");
            code.invokestatic(MOD_THREADS, named ? "onConstructNamed" : "onConstruct", ON_CONSTRUCT);
            return;
        }
        if (site.owner.startsWith("java/util/logging/")) {
            // realpack-r6 NB1 (JulErrors): construct as written, then hand a copy of the receiver,
            // initialized by the call, to the hook. The arguments wait in fresh locals so that the
            // copy can be made under them.
            int[] slots = new int[ctor.parameterCount()];
            for (int p = slots.length - 1; p >= 0; p--) {
                TypeKind kind = TypeKind.from(ctor.parameterType(p));
                slots[p] = code.allocateLocal(kind);
                code.storeLocal(kind, slots[p]);
            }
            code.dup();
            for (int p = 0; p < slots.length; p++) code.loadLocal(TypeKind.from(ctor.parameterType(p)), slots[p]);
            code.invokespecial(type, "<init>", ctor);
            code.invokestatic(BOUNDARY, "containHandler",
                    MethodTypeDesc.of(CD_void, ClassDesc.of("java.util.logging.Handler")));
            return;
        }
        if (!site.owner.equals("java/util/Random")) throw new AssertionError(site.key());
        code.dup();
        code.lconst_0();
        code.invokespecial(type, "<init>", MethodTypeDesc.of(CD_void, CD_long));
        code.invokestatic(BOUNDARY, "unseeded", MethodTypeDesc.of(CD_void, type));
    }

    /**
     * Refuses an INIT constructor admitted for the JDK class alone when it may be the
     * {@code super(...)} call of a direct subclass, which GatedGen does not count as buildable:
     * the overrides and inherited members of a subclass were not read. {@code new} of the JDK
     * class inside such a subclass is refused with it. The operands may stay under the throw.
     */
    private static void refuseSuper(CodeBuilder code, Site site) {
        if (!site.owner.equals(SUPERCLASS.get())) return;
        code.ldc(site.key()).invokestatic(BOUNDARY, "refuseSubclass", MethodTypeDesc.of(CD_void, CD_String));
    }

    private static void refuse(CodeBuilder code, String key) {
        code.ldc(key);
        code.invokestatic(BRIDGE, "refuse", MethodTypeDesc.of(ClassDesc.of("decaf.rt.Refused"), CD_String));
        code.athrow();
    }

    private Site site(InvokeInstruction i) {
        return site(i.owner().asInternalName(), i.name().stringValue(), i.type().stringValue(),
                switch (i.opcode()) {
                    case INVOKESTATIC -> 1;
                    case INVOKESPECIAL -> 2;
                    default -> 0;
                });
    }

    private Site lambdaSite(InvokeDynamicInstruction i) {
        if (!isLambda(i.bootstrapMethod()) || i.bootstrapArgs().size() < 2 ||
                !(i.bootstrapArgs().get(1) instanceof DirectMethodHandleDesc h)) return null;
        Site site = site(h.owner().descriptorString().substring(1, h.owner().descriptorString().length() - 1),
                h.methodName(), h.lookupDescriptor(),
                switch (h.kind()) {
                    case STATIC, INTERFACE_STATIC -> 1;
                    case SPECIAL, INTERFACE_SPECIAL, CONSTRUCTOR -> 2;
                    default -> 0;
                });
        // H6 review round 2: `Object::getClass` as a method reference reports a stand-in's
        // JDK class too, through a forwarder (`FileStreams.classOf`). The forwarder reads the
        // site's name, so a passed JDK member gets its own `Site`: `site`'s JDK fast path
        // returns the shared, nameless `PASS_SITE` (optplan3).
        // Review round 7 (B2): through an interface too (`Closeable::getClass`,
        // `AutoCloseable::getClass` are INTERFACE_VIRTUAL handles). No SPECIAL or STATIC handle
        // can reach a stand-in: `getClass` is not static, and `super::getClass` runs on `this`,
        // a mod class, which no `new` swap ever makes a stand-in.
        if (site.action == Action.PASS
                && (h.kind() == DirectMethodHandleDesc.Kind.VIRTUAL
                        || h.kind() == DirectMethodHandleDesc.Kind.INTERFACE_VIRTUAL)
                && h.methodName().equals("getClass") && h.lookupDescriptor().equals("()Ljava/lang/Class;")) {
            return new Site(h.owner().descriptorString().substring(1, h.owner().descriptorString().length() - 1),
                    "getClass", "()Ljava/lang/Class;", Action.PASS, 0);
        }
        // A forwarder must apply exactly the same checks as a direct instruction, including
        // interface dispatch (Message::getFormattedMessage) and mutable, non-String sinks.
        if (h.kind() != DirectMethodHandleDesc.Kind.CONSTRUCTOR
                && i.invokedynamic().bootstrap().arguments().get(1) instanceof MethodHandleEntry handle) {
            Opcode opcode = switch (h.kind()) {
                case INTERFACE_VIRTUAL -> Opcode.INVOKEINTERFACE;
                case VIRTUAL -> Opcode.INVOKEVIRTUAL;
                case STATIC, INTERFACE_STATIC -> Opcode.INVOKESTATIC;
                case SPECIAL, INTERFACE_SPECIAL -> Opcode.INVOKESPECIAL;
                default -> throw new AssertionError(h);
            };
            InvokeInstruction call = InvokeInstruction.of(opcode, handle.reference());
            if (checkedStringResult(call) || site.action == Action.PASS && stringSink(call) != null
                    || stringSink(call) == StringSink.LOG) {
                return new Site(call.owner().asInternalName(), h.methodName(), h.lookupDescriptor(),
                        site.action, site.kind, call);
            }
        }
        return site.action == Action.PASS ? null : site;
    }

    private static final Site PASS_SITE = new Site("", "", "", Action.PASS, 0);

    private Site site(String owner, String name, String descriptor, int kind) {
        // A super call is necessarily on this mod subclass, never the private final
        // CommonPoolWorker. Keep the JVM's special dispatch, including inherited targets.
        // The virtual model would re-enter an override calling super and overflow the stack.
        Site site = resolvedSite(owner, name, descriptor, kind);
        if (kind == 2 && site.action == Action.MODEL && site.owner.equals("java/lang/Thread")
                && name.equals("getContextClassLoader") && descriptor.equals("()Ljava/lang/ClassLoader;")) {
            return PASS_SITE;
        }
        // The same for a mod's `CommandDispatcher` subclass whose `register` calls super: its
        // receiver is never the game's dispatcher (GameCommands#ownRegister).
        if (kind == 2 && site.action == Action.MODEL && GameCommands.registers(site.owner, name)) {
            return PASS_SITE;
        }
        return site;
    }

    private Site resolvedSite(String owner, String name, String descriptor, int kind) {
        // Strict allow-list fast-path: JDK and array owners have no class-input dependencies
        // and never consult `shapes` or `chains`, matching `resolve()` exactly while avoiding
        // `Member`/`Resolution` allocations and `ConcurrentHashMap` traffic on ~55% of calls.
        boolean jdk = Policy.jdk(owner);
        if (jdk || owner.startsWith("[")) {
            Action action = Policy.direct(owner, name, descriptor);
            if (action == Action.PASS) {
                if (kind == 0 && jdk && GatedMembers.interfaceSelects(owner, name, descriptor)) {
                    return new Site(owner, name, descriptor, Action.SELECT, 0);
                }
                return PASS_SITE;
            }
            return new Site(owner, name, descriptor, action, kind);
        }
        Member member = new Member(owner, name, descriptor, kind);
        Resolution result = sites.computeIfAbsent(member, this::resolve);
        inputs.dependAll(result.inputs);
        return result.site;
    }

    private Resolution resolve(Member member) {
        String owner = member.owner, name = member.name, descriptor = member.descriptor;
        Action action = Policy.direct(owner, name, descriptor);
        Site site = new Site(owner, name, descriptor, action, member.kind);
        // H7 adversarial round 2: a JDK interface member Policy passes that an extendable JDK
        // class selects to a gated one: Future f = new RecursiveTask<>() {...}; f.get(300, ms)
        // blocked for real (GatedMembers#interfaceSelects). The receiver's class decides.
        if (action == Action.PASS && member.kind == 0 && Policy.jdk(owner)
                && GatedMembers.interfaceSelects(owner, name, descriptor)) {
            return new Resolution(new Site(owner, name, descriptor, Action.SELECT, 0), Set.of());
        }
        if (action != Action.PASS || name.equals("<init>") || owner.startsWith("[") || Policy.jdk(owner)) {
            return new Resolution(site, Set.of());
        }
        Set<String> dependencies = new HashSet<>();
        Shape own = shape(owner, dependencies);
        String key = name + descriptor;
        if (own.methods.contains(key)) {
            if (selects(member, owner, key, dependencies)) site = new Site(owner, name, descriptor, Action.SELECT, 0);
            return new Resolution(site, Set.copyOf(dependencies));
        }

        Chain chain = chains.computeIfAbsent(owner, this::chain);
        dependencies.addAll(chain.inputs);
        // H7 (docs/hotspot/mixin.md): a call this hierarchy does not declare, through a class a
        // selected mixin targets, may reach a method the weave adds, including a JDK default
        // method of an interface the mixin adds. This rewrite may run before that class is
        // woven, so the site goes through the boundary, which counts it if the woven receiver
        // inherits a JDK method there and runs it directly otherwise. Every non-static kind:
        // an invokespecial ({@code super.parallelStream()} in a subclass of the target)
        // reaches an inherited default the same way. A static call cannot: interface statics
        // are not inherited, and a mixin cannot change a class's superclass.
        if (member.kind != 1 && anyKeptTarget(chain.inputs)
                && declaration(owner, key, new HashSet<>(), dependencies).isEmpty()) {
            return new Resolution(new Site(owner, name, descriptor, Action.COUNT, member.kind),
                    Set.copyOf(dependencies));
        }
        boolean monitor = name.equals("wait") || name.equals("notify") || name.equals("notifyAll");
        if (monitor || anyGatedParent(chain.gatedOwners, name, descriptor)) {
            String declared = declaration(owner, key, new HashSet<>(), dependencies);
            if (!declared.isEmpty()) {
                Action inherited = Policy.direct(declared, name, descriptor);
                if (inherited != Action.PASS) site = new Site(declared, name, descriptor, inherited, member.kind);
            }
        }
        if (site.action == Action.PASS && member.kind == 0
                && (GatedMembers.gated(name, descriptor) || LibraryPolicy.gatedVirtual(name, descriptor))
                && selects(member, declaration(owner, key, new HashSet<>(), dependencies), key, dependencies)) {
            site = new Site(owner, name, descriptor, Action.SELECT, 0);
        }
        return new Resolution(site, Set.copyOf(dependencies));
    }

    private boolean anyKeptTarget(Set<String> chainInputs) {
        for (String t : chainInputs) {
            if (inputs.keptTarget(t)) return true;
        }
        return false;
    }

    private static boolean anyGatedParent(Set<String> gatedOwners, String name, String descriptor) {
        if (gatedOwners.isEmpty()) return false;
        for (String parent : gatedOwners) {
            if (Policy.direct(parent, name, descriptor) != Action.PASS) return true;
        }
        return false;
    }

    /**
     * H7 adversarial round (docs/hotspot/mixin.md, "Dispatch through a mod interface"): a
     * virtual or interface call whose owner is a mod type resolves to {@code declared}. If
     * that declaration is abstract or an interface method, Java selects the method from the
     * receiver's class, and {@code class W extends Thread implements Startable} makes
     * {@code ((Startable) w).start()} select {@code Thread.start}: the JDK method runs with no
     * site of its own, Mixin or not. When some JDK method with this name and descriptor is
     * gated ({@link GatedMembers}), link a SELECT site, which applies the selected method's
     * own policy per receiver class. Every other call through the declaration stays PASS.
     */
    private boolean selects(Member member, String declared, String key, Set<String> dependencies) {
        if (member.kind != 0 || declared.isEmpty()
                || !(GatedMembers.gated(member.name, member.descriptor)
                        || LibraryPolicy.gatedVirtual(member.name, member.descriptor))) {
            return false;
        }
        return shape(declared, dependencies).selecting.contains(key);
    }

    private Chain chain(String owner) {
        Set<String> names = new HashSet<>();
        Set<String> dependencies = new HashSet<>();
        List<String> queue = new ArrayList<>();
        queue.add(owner);
        Set<String> gated = new HashSet<>();
        for (int i = 0; i < queue.size(); i++) {
            String type = queue.get(i);
            if (!names.add(type) || type.equals("java/lang/Object")) continue;
            if (Policy.canGateMethods(type)) gated.add(type);
            Shape shape = shape(type, dependencies);
            if (shape.superclass != null) queue.add(shape.superclass);
            queue.addAll(shape.interfaces);
        }
        return new Chain(Set.copyOf(gated), Set.copyOf(dependencies));
    }

    private String declaration(String owner, String member, Set<String> seen, Set<String> dependencies) {
        if (owner == null || !seen.add(owner)) return "";
        Shape shape = shape(owner, dependencies);
        if (shape.methods.contains(member)) return owner;
        String parent = declaration(shape.superclass, member, seen, dependencies);
        if (!parent.isEmpty()) return parent;
        for (String iface : shape.interfaces) {
            parent = declaration(iface, member, seen, dependencies);
            if (!parent.isEmpty()) return parent;
        }
        return "";
    }

    private Shape shape(String type, Set<String> dependencies) {
        if (Policy.jdk(type)) {
            dependencies.add(ClassInputs.platformKey(type));
            var platform = JDK_SHAPES.computeIfAbsent(type, Rewrite::readPlatformShape);
            if (platform.isPresent()) return platform.get();
        }
        dependencies.add(type);
        return shapes.computeIfAbsent(type, this::readShape);
    }

    private static Optional<Shape> readPlatformShape(String type) {
        var url = ClassLoader.getPlatformClassLoader().getResource(type + ".class");
        if (url == null || !url.getProtocol().equals("jrt")) return Optional.empty();
        try (var in = url.openStream()) {
            return Optional.of(parseShape(in.readAllBytes()));
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    private Shape readShape(String type) {
        byte[] bytes = inputs.bytes(type);
        if (bytes == null) return new Shape(null, List.of(), Set.of(), Set.of());
        return parseShape(bytes);
    }

    private static Shape parseShape(byte[] bytes) {
        ClassModel model = CLASS_FILE.parse(bytes);
        List<String> interfaces = model.interfaces().stream().map(c -> c.asInternalName()).toList();
        Set<String> methods = new HashSet<>();
        Set<String> selecting = new HashSet<>();
        boolean isInterface = (model.flags().flagsMask() & ClassFile.ACC_INTERFACE) != 0;
        model.methods().forEach(m -> {
            String key = m.methodName().stringValue() + m.methodType().stringValue();
            methods.add(key);
            int flags = m.flags().flagsMask();
            if ((flags & ClassFile.ACC_ABSTRACT) != 0 || isInterface &&
                    (flags & (ClassFile.ACC_PRIVATE | ClassFile.ACC_STATIC)) == 0) selecting.add(key);
        });
        return new Shape(model.superclass().map(c -> c.asInternalName()).orElse(null), interfaces, methods,
                selecting);
    }

    private static boolean executorCast(TypeCheckInstruction t) {
        return t.opcode() == Opcode.CHECKCAST &&
                t.type().asInternalName().equals("java/util/concurrent/ThreadPoolExecutor");
    }

    private static boolean consoleField(FieldInstruction f) {
        return f.opcode() == Opcode.GETSTATIC && f.owner().asInternalName().equals("java/lang/System")
                && (f.name().equalsString("out") || f.name().equalsString("err"));
    }

    /**
     * A field the mod may not touch. Besides the JDK internals, Decaf's own classes (with the
     * Mixin service under Fabric's name, realpack-r20) and the refused {@code System} fields:
     * a parent library's {@code PrintStream} field. The library filled it with a host stream ({@code System.err} for log4j's
     * {@code SimpleProvider.Config.INSTANCE.stream} and LWJGL's {@code APIUtil.DEBUG_STREAM},
     * the only such public fields in the game's libraries), and {@code PrintStream} passes as
     * in-memory IO ({@code Audited}), so a mod holding one would print to Decaf's console.
     */
    private static boolean deniedField(FieldInstruction f) {
        String owner = f.owner().asInternalName();
        if (f.type().equalsString("Ljava/io/PrintStream;") && LibraryPolicy.library(owner)) return true;
        return owner.startsWith("jdk/internal/") || owner.startsWith("sun/misc/") ||
                owner.startsWith("decaf/rt/") || owner.equals(Policy.MIXIN_SERVICE) ||
                owner.equals("java/lang/System") && Policy.direct(owner, f.name().stringValue(),
                        f.type().stringValue()) == Action.REFUSE;
    }

    private static boolean guardedLibraryField(FieldInstruction f) {
        if (f.opcode() != Opcode.GETSTATIC) return false;
        String name = f.name().stringValue();
        String desc = f.type().stringValue();
        return LibraryPolicy.countedStaticField(f.owner().asInternalName(), name, desc)
                || LibraryPolicy.possibleInheritedField(name, desc);
    }

    private static boolean unsafeConstant(ConstantDesc value) {
        return value instanceof MethodHandleDesc || value instanceof DynamicConstantDesc<?>;
    }

    private static boolean isLambda(DirectMethodHandleDesc bootstrap) {
        return bootstrap.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                && (bootstrap.methodName().equals("metafactory") || bootstrap.methodName().equals("altMetafactory"));
    }

    private static boolean deniedBootstrap(InvokeDynamicInstruction i) {
        DirectMethodHandleDesc b = i.bootstrapMethod();
        String owner = b.owner().descriptorString();
        String name = b.methodName();
        if (isLambda(b)) {
            List<ConstantDesc> args = i.bootstrapArgs();
            if (args.size() < 3 || !(args.get(1) instanceof DirectMethodHandleDesc h)) return true;
            return switch (h.kind()) {
                case GETTER, SETTER, STATIC_GETTER, STATIC_SETTER -> true;
                default -> {
                    for (ConstantDesc a : args) {
                        if (a != h && unsafeConstant(a)) yield true;
                    }
                    yield false;
                }
            };
        }
        if (owner.equals("Ljava/lang/runtime/ObjectMethods;") && name.equals("bootstrap")) {
            // Record object methods are allowed to read the record's own fields.
            for (ConstantDesc a : i.bootstrapArgs()) {
                if (a instanceof DynamicConstantDesc<?>
                        || a instanceof DirectMethodHandleDesc h && h.kind() != DirectMethodHandleDesc.Kind.GETTER) {
                    return true;
                }
            }
            return false;
        }
        if (owner.equals("Ljava/lang/runtime/SwitchBootstraps;") && name.equals("typeSwitch")) {
            for (ConstantDesc arg : i.bootstrapArgs()) {
                if (unsafeConstant(arg) && !enumLabel(arg)) return true;
            }
            return false;
        }
        if (!(owner.equals("Ljava/lang/invoke/StringConcatFactory;")
                && (name.equals("makeConcat") || name.equals("makeConcatWithConstants"))
                || owner.equals("Ljava/lang/runtime/SwitchBootstraps;")
                && (name.equals("typeSwitch") || name.equals("enumSwitch")))) {
            return true;
        }
        for (ConstantDesc arg : i.bootstrapArgs()) {
            if (unsafeConstant(arg)) return true;
        }
        return false;
    }

    private static boolean enumLabel(ConstantDesc label) {
        if (!(label instanceof DynamicConstantDesc<?> enumDesc) ||
                !constantInvocation(enumDesc, "Ljava/lang/Enum$EnumDesc;")) return false;
        var args = enumDesc.bootstrapArgs();
        return args.length == 3 && args[2] instanceof String &&
                staticHandle(args[0], "Ljava/lang/Enum$EnumDesc;", "of",
                        "(Ljava/lang/constant/ClassDesc;Ljava/lang/String;)Ljava/lang/Enum$EnumDesc;") &&
                args[1] instanceof DynamicConstantDesc<?> classDesc &&
                constantInvocation(classDesc, "Ljava/lang/constant/ClassDesc;") &&
                classDesc.bootstrapArgs().length == 2 &&
                staticHandle(classDesc.bootstrapArgs()[0], "Ljava/lang/constant/ClassDesc;", "of",
                        "(Ljava/lang/String;)Ljava/lang/constant/ClassDesc;") &&
                classDesc.bootstrapArgs()[1] instanceof String;
    }

    private static boolean constantInvocation(DynamicConstantDesc<?> constant, String type) {
        return constant.constantName().equals("invoke") && constant.constantType().descriptorString().equals(type) &&
                staticHandle(constant.bootstrapMethod(), "Ljava/lang/invoke/ConstantBootstraps;", "invoke",
                        "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/Class;" +
                        "Ljava/lang/invoke/MethodHandle;[Ljava/lang/Object;)Ljava/lang/Object;");
    }

    private static boolean staticHandle(ConstantDesc constant, String owner, String name, String descriptor) {
        return constant instanceof DirectMethodHandleDesc handle &&
                (handle.kind() == DirectMethodHandleDesc.Kind.STATIC ||
                        handle.kind() == DirectMethodHandleDesc.Kind.INTERFACE_STATIC) &&
                handle.owner().descriptorString().equals(owner) && handle.methodName().equals(name) &&
                handle.lookupDescriptor().equals(descriptor);
    }
}
