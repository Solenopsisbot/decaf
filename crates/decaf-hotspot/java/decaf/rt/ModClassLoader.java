package decaf.rt;

import static java.lang.constant.ConstantDescs.*;

import decaf.rt.sandbox.ClassInputs;
import decaf.rt.sandbox.Boundary;
import decaf.rt.sandbox.Rewrite;
import decaf.rt.sandbox.RewriteCache;

import java.io.Closeable;
import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassElement;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassHierarchyResolver;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.LookupSwitchInstruction;
import java.lang.classfile.instruction.TableSwitchInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.DynamicCallSiteDesc;
import java.lang.constant.MethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.net.JarURLConnection;
import java.net.URL;
import java.net.URLClassLoader;
import java.net.URLConnection;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.ServiceLoader;

/**
 * Loads one mod set's classes (the jar and its nested jars, extracted by Rust) on the real
 * JDK, with load-time rewrites for sandboxed calls, shim fields and lambda identity:
 *
 * <ul>
 *   <li>{@code getstatic/putstatic/getfield/putfield} on a shim class become
 *       {@code invokestatic} of the shim's accessor ({@code $g$name} and friends), so the
 *       host answers every field the game owns. Both instructions are three bytes, so no
 *       offset moves.</li>
 *   <li>{@code invokedynamic} through {@code LambdaMetafactory} gets {@link Lambdas} as its
 *       bootstrap, with the source method and site appended, so the lambda's key matches
 *       Decaf's.</li>
 * </ul>
 *
 * Everything else is HotSpot's own: verification, linking, the JDK, invokedynamic string
 * concatenation, records, switch-on-strings.
 */
public class ModClassLoader extends URLClassLoader {
    /** Shim classes: internal name to {interface?}. */
    private final Map<String, Boolean> shims;
    /** Shim enum constants: {@code owner.name}; real fields, never rewritten. */
    private final Set<String> enumConstants = new HashSet<>();
    private final ShimFields fullFields;
    private final ClassInputs inputs = new ClassInputs(this::getResource, this::openResource);
    private final Rewrite sandbox = new Rewrite(inputs);
    private final RewriteCache rewriteCache;
    private final ClassFile plainClassFile = ClassFile.of();
    private final java.util.concurrent.ConcurrentHashMap<ClassDesc, ClassHierarchyResolver.ClassHierarchyInfo> hierarchyCache =
            new java.util.concurrent.ConcurrentHashMap<>();
    private final ClassHierarchyResolver hierarchyBase = ClassHierarchyResolver.ofResourceParsing(this)
            .orElse(ClassHierarchyResolver.defaultResolver())
            .orElse(desc -> ClassHierarchyResolver.ClassHierarchyInfo.ofClass(CD_Object));
    private final ClassFile rewriteClassFile = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(type -> {
        if (type.isClassOrInterface()) {
            String descriptor = type.descriptorString();
            inputs.depend(descriptor.substring(1, descriptor.length() - 1));
        }
        ClassHierarchyResolver.ClassHierarchyInfo info = hierarchyCache.get(type);
        if (info == null) {
            info = hierarchyBase.getClassInfo(type);
            if (info != null) hierarchyCache.putIfAbsent(type, info);
        }
        return info;
    }));
    private final ClassLoader serviceResources = new ClassLoader(null) {
        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            return ModClassLoader.this.loadClass(name, resolve);
        }

        @Override
        public Enumeration<URL> getResources(String name) throws IOException {
            return ModClassLoader.this.findResources(name);
        }
    };
    /** Scale-2: package to jars, so a lookup asks only the jars that can answer (null: off). */
    private final JarIndex index;
    /** Weak set of jar/file streams handed out by {@link #getResourceAsStream}, closed on {@link #close()}. */
    private final java.util.WeakHashMap<Closeable, Void> openStreams = new java.util.WeakHashMap<>();
    public int cacheHits;
    public int transformed;
    public long transformNanos;

    static {
        registerAsParallelCapable();
    }

    public ModClassLoader(String[] jars, String facts, ClassLoader parent) throws IOException {
        this(jars, facts, parent, "");
    }

    /**
     * @param cacheContext H7: the weave context ({@code decaf.rt.mixin.Weaving#context}), which
     *     names the rewrite cache file alongside the jars and facts; empty without a weave
     */
    protected ModClassLoader(String[] jars, String facts, ClassLoader parent, String cacheContext) throws IOException {
        super(urls(jars), parent);
        // H9 (docs/hotspot/scale.md): the constructor's own time, rewrite-cache jar scans and the
        // facts parse, is the LOADER phase.
        Scale.begin();
        // The body keeps its indentation so this hook stays a small diff for H5a/H6/H7.
        try {
        // Before anything below looks a class up through this loader.
        index = JarIndex.of(super.getURLs());
        inputs.childFirst(this::childFirst);
        // H7 adversarial round 2: a library name this loader defines from a mod jar, or a shim
        // of the game's, is not the parent's library (docs/hotspot/sandbox.md, "Game libraries").
        Rewrite.localClasses(this::definesItself);
        Boundary.initializeLogging();
        Map<Path, RewriteCache.PreScan> preScanned = Map.of();
        if (index != null) {
            var raw = index.takeScanned();
            if (!raw.isEmpty()) {
                var map = new HashMap<Path, RewriteCache.PreScan>(raw.size() * 2);
                raw.forEach((p, s) -> map.put(p, new RewriteCache.PreScan(s.fingerprint(), s.rawClassPath())));
                preScanned = map;
            }
        }
        rewriteCache = new RewriteCache(inputs, Path.of(facts), super.getURLs(), getClass(), cacheContext, preScanned);
        // Facts are scanned in place: a cold JVM must not load BufferedReader or the regex engine
        // (String.split compiles a Pattern) on the way to the first mod.
        // H3's full-surface facts file (~23 MiB) starts with `# decaf-shims 1 <digest>` on line 1
        // and serves its class index from the shim jar (`ShimFields.index`), so reading only the
        // first line avoids a 23 MiB Old-Gen byte[] spike and skips parsing 186k unused rows.
        Path factsPath = Path.of(facts);
        String shimDigest = readFullSurfaceDigest(factsPath);
        if (shimDigest != null) {
            var shimIndex = ShimFields.index(parent, shimDigest);
            shims = null;
            fullFields = new ShimFields(this, parent, inputs, shimIndex);
            return;
        }
        byte[] raw = Files.readAllBytes(factsPath);
        Map<String, Boolean> parsed = null;
        for (int at = 0; at < raw.length; ) {
            int end = at;
            while (end < raw.length && raw[end] != '\n') end++;
            int stop = end > at && raw[end - 1] == '\r' ? end - 1 : end;
            if (stop > at && raw[at] == '#') {
                String line = new String(raw, at, stop - at, StandardCharsets.UTF_8);
                if (line.startsWith("# decaf-shims 1 ")) {
                    shimDigest = line.substring("# decaf-shims 1 ".length());
                    break;
                }
            }
            if (parsed == null) parsed = new HashMap<>();
            // C <flags> <owner> <super> ... and E <owner> <name>, the two rows the loader reads.
            int kind = raw[at];
            int first = -1;
            int second = -1;
            int third = -1;
            for (int i = at; i < stop; i++) {
                if (raw[i] == ' ') {
                    if (first < 0) first = i;
                    else if (second < 0) second = i;
                    else { third = i; break; }
                }
            }
            if (second >= 0) {
                int ownerEnd = third > 0 ? third : stop;
                if (kind == 'C') {
                    parsed.put(new String(raw, second + 1, ownerEnd - second - 1, StandardCharsets.UTF_8),
                            (Integer.decode(new String(raw, first + 1, second - first - 1,
                                    StandardCharsets.UTF_8)) & ClassFile.ACC_INTERFACE) != 0);
                } else if (kind == 'E') {
                    enumConstants.add(new String(raw, first + 1, second - first - 1,
                            StandardCharsets.UTF_8) + "." + new String(raw, second + 1, ownerEnd - second - 1,
                            StandardCharsets.UTF_8));
                }
            }
            at = end + 1;
        }
        if (shimDigest != null) {
            enumConstants.clear();
            var shimIndex = ShimFields.index(parent, shimDigest);
            shims = null;
            fullFields = new ShimFields(this, parent, inputs, shimIndex);
            return;
        }
        fullFields = null;
        shims = parsed == null ? new HashMap<>() : parsed;
        } finally {
            Scale.end(Scale.LOADER);
        }
    }

    private static String readFullSurfaceDigest(Path path) throws IOException {
        byte[] head = new byte[256];
        int len = 0;
        try (InputStream in = Files.newInputStream(path)) {
            while (len < head.length) {
                int n = in.read(head, len, head.length - len);
                if (n < 0) break;
                for (int i = len; i < len + n; i++) {
                    if (head[i] == '\n') {
                        int stop = i > 0 && head[i - 1] == '\r' ? i - 1 : i;
                        String first = new String(head, 0, stop, StandardCharsets.UTF_8);
                        return first.startsWith("# decaf-shims 1 ")
                                ? first.substring("# decaf-shims 1 ".length())
                                : null;
                    }
                }
                len += n;
            }
        }
        int stop = len > 0 && head[len - 1] == '\r' ? len - 1 : len;
        String first = new String(head, 0, stop, StandardCharsets.UTF_8);
        return first.startsWith("# decaf-shims 1 ")
                ? first.substring("# decaf-shims 1 ".length())
                : null;
    }

    static URL[] urls(String[] jars) throws IOException {
        URL[] out = new URL[jars.length];
        for (int i = 0; i < jars.length; i++) out[i] = Path.of(jars[i]).toUri().toURL();
        return out;
    }

    /**
     * Whether {@link #loadClass} and {@link #getResource} find {@code name} in this loader's
     * own jars before asking the parent. This loader is parent-first, as {@code URLClassLoader}
     * is; a loader that delegates to its own jars first overrides this. The rewrite cache
     * fingerprints a dependency from whichever copy this order selects.
     */
    protected boolean childFirst(String name) {
        return false;
    }

    /** Binary names this loader was asked for and no path supplies, in lookup order. */
    private final List<String> missing = new ArrayList<>();

    /**
     * Every lookup this loader fails: a mod class, the JVM resolving a reference or
     * reflective code asking, for a name this loader's URLs or its parent would supply.
     * The JVM turns the failure into a {@code NoClassDefFoundError} that mod code may
     * catch, so the absence would otherwise leave no trace: the class is missing from
     * Decaf's class path, and a dependency the real pack supplies would answer.
     */
    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        // H9: a parent's class, a local one found through the parent-first order, or none.
        int phase = Scale.MISSING;
        Scale.begin();
        try {
            Class<?> type = super.loadClass(name, resolve);
            phase = type.getClassLoader() == this ? Scale.LOOKUP : Scale.PARENT;
            return type;
        } catch (ClassNotFoundException e) {
            synchronized (missing) {
                if (missing.size() < 65_536) missing.add(name);
            }
            throw e;
        } finally {
            Scale.end(phase);
        }
    }

    /** {@link #missing}, for the launcher to count one load per entry. */
    public String[] missingLoads() {
        synchronized (missing) {
            return missing.toArray(String[]::new);
        }
    }

    @Override
    protected Class<?> findClass(String name) throws ClassNotFoundException {
        // H2 review: the runtime's packages are its own. A mod class there could pose as a
        // placeholder (decaf.rt.placeholder, implementing decaf.rt.Placeholder) or reach
        // package-private runtime members.
        if (name.startsWith("decaf.rt.")) throw new ClassNotFoundException(name + ": runtime package");
        // H9: findClass's own time is READ; the weave, the rewrite and the define are timed apart.
        Scale.begin();
        try {
            return find(name);
        } finally {
            Scale.end(Scale.READ);
        }
    }

    /** Open a jar resource through this loader's own {@link JarIndex} pool, falling back to {@link ClassInputs#open}. */
    public InputStream openResource(URL url) throws IOException {
        JarIndex idx = this.index;
        if (idx != null) {
            InputStream in = idx.open(url);
            if (in != null) return in;
        }
        return ClassInputs.open(url);
    }

    private Class<?> find(String name) throws ClassNotFoundException {
        String path = name.replace('.', '/') + ".class";
        URL url = findResource(path);
        if (url == null) {
            // H7 (docs/hotspot/mixin.md): a class Mixin generates has no resource.
            byte[] generated = generateClass(name);
            if (generated == null) throw new ClassNotFoundException(name);
            generated = timedTransform(generated);
            return timedDefine(name, generated);
        }
        byte[] bytes;
        try (InputStream in = openResource(url)) {
            bytes = in.readAllBytes();
        } catch (IOException e) {
            throw new ClassNotFoundException(name, e);
        }
        long t0 = System.nanoTime();
        // H7: weave first, then H6's rewrite of the woven bytes. A woven class's cache entry
        // is keyed by the woven bytes too: they reflect every config, mixin, plugin answer
        // and the Mixin build, none of which the jar's own fingerprint covers.
        String key = RewriteCache.key(url, null);
        byte[] woven;
        Scale.begin();
        try {
            woven = weave(name, bytes);
        } finally {
            Scale.end(Scale.WEAVE);
        }
        if (woven != bytes) {
            String internal = name.replace('.', '/');
            key += "\nmixin " + ClassInputs.digest(woven);
            // H7: H6's hierarchy queries read the woven class, mixin-added supertypes included.
            inputs.woven(internal, woven);
            sandbox.woven(internal);
            hierarchyCache.remove(ClassDesc.ofInternalName(internal));
        }
        Scale.begin();
        try {
            bytes = transform(woven, key);
        } finally {
            Scale.end(Scale.REWRITE);
        }
        transformNanos += System.nanoTime() - t0;
        return timedDefine(name, bytes);
    }

    /** H9: {@link #transform(byte[])} as the REWRITE phase. */
    private byte[] timedTransform(byte[] bytes) {
        Scale.begin();
        try {
            return transform(bytes);
        } finally {
            Scale.end(Scale.REWRITE);
        }
    }

    /** H9: {@code defineClass} as the DEFINE phase; superclasses it loads are charged to their own phases. */
    private Class<?> timedDefine(String name, byte[] bytes) {
        Scale.begin();
        try {
            return defineClass(name, bytes, 0, bytes.length);
        } finally {
            Scale.end(Scale.DEFINE);
        }
    }

    /**
     * H7: Mixin starts selecting. Until {@link #weaveTargets}, H6 treats every local class as
     * a possible mixin target and the rewrite cache is bypassed.
     */
    protected void weaveSelecting() {
        inputs.selecting();
    }

    /**
     * H7: Mixin has selected. {@code targets} holds the classes the mixins it will apply
     * target (binary names), each with a digest of those mixins. The rewrite cache records
     * them by that value, never as implied by the jar, and H6 fails closed on a call it
     * cannot resolve through one (see Rewrite).
     */
    protected void weaveTargets(java.util.Map<String, String> targets) {
        var internal = new java.util.HashMap<String, String>();
        targets.forEach((name, mixins) -> internal.put(name.replace('.', '/'), mixins));
        inputs.kept(internal);
    }

    /**
     * H7: Mixin selected a config a mod added late. {@code targets} replaces the kept
     * targets, and the rewrite cache is bypassed for the rest of the launch: its entries,
     * and those this launch stored, were made for the first selection.
     */
    protected void weaveReselected(java.util.Map<String, String> targets) {
        weaveTargets(targets);
        inputs.bypassCache();
    }

    /**
     * H7: the class Mixin makes of {@code bytes}, or {@code bytes} itself when nothing
     * targets it. This loader applies no mixins; {@code FabricClassLoader} does.
     */
    protected byte[] weave(String name, byte[] bytes) {
        return bytes;
    }

    /** H7: the bytes of a class Mixin generates (no resource supplies it), or null. */
    protected byte[] generateClass(String name) {
        return null;
    }

    byte[] transform(byte[] bytes) {
        return transform(bytes, RewriteCache.key(null, bytes));
    }

    /** A class read from {@code resource}, a {@code jar:} URL, as the loader's own lookup does. */
    byte[] transform(byte[] bytes, URL resource) {
        return transform(bytes, RewriteCache.key(resource, bytes));
    }

    private byte[] transform(byte[] bytes, String key) {
        var cache = rewriteCache.forClass(key);
        // H7: while Mixin selects, which classes it weaves is not known (ClassInputs.selecting),
        // and after a late config the cache's entries name another selection.
        if (cache == null || !inputs.cacheable()) return rewriteClass(bytes);
        byte[] cached = cache.lookup(key, bytes);
        if (cached != null) {
            cacheHits++;
            return cached;
        }
        Set<String> previous = inputs.begin();
        Set<String> dependencies;
        byte[] rewritten;
        try {
            rewritten = rewriteClass(bytes);
        } finally {
            dependencies = inputs.end(previous);
        }
        // Cache even a pass-through decision. Otherwise warm startup must classify
        // all of the ordinary classes again.
        cache.store(key, dependencies, bytes, rewritten);
        return rewritten;
    }

    /**
     * Flush and release transient startup/rewrite caches and idle per-jar ZIP handles after mod
     * initialization. Every cleared structure reloads or recomputes transparently on demand if a
     * class or resource loads later.
     */
    public void releaseStartupCaches() {
        rewriteCache.releaseMemory();
        sandbox.clearTransientCaches();
        inputs.clearTransientCaches();
        if (fullFields != null) fullFields.clearTransientCaches();
        hierarchyCache.clear();
        if (index != null) index.releaseIdleLoaders();
    }

    @Override public void close() throws IOException {
        IOException first = null;
        List<Closeable> toClose;
        synchronized (openStreams) {
            toClose = new ArrayList<>(openStreams.keySet());
            openStreams.clear();
        }
        for (Closeable stream : toClose) {
            try {
                stream.close();
            } catch (IOException e) {
                if (first == null) first = e;
                else first.addSuppressed(e);
            }
        }
        rewriteCache.flush();
        if (index != null) {
            try {
                index.close();
            } catch (IOException e) {
                if (first == null) first = e;
                else first.addSuppressed(e);
            }
        }
        try {
            super.close();
        } catch (IOException e) {
            if (first == null) first = e;
            else first.addSuppressed(e);
        }
        if (first != null) throw first;
    }

    /**
     * Scale-2: {@code URLClassLoader.findResource} asks every jar in class path order until one
     * has the entry. {@link JarIndex} asks only the jars holding the name's package, and its
     * URL comes from the JDK for the same jar (see there), so the answer is the same.
     */
    @Override
    public URL findResource(String name) {
        JarIndex index = this.index;
        if (index == null) return super.findResource(name);
        if (JarIndex.checking()) return index.check(name, super.findResource(name));
        URL url = index.find(name);
        return url == JarIndex.UNKNOWN ? super.findResource(name) : url;
    }

    /** Route {@code findResources} through {@link JarIndex} too so {@code super.ucp} stays closed. */
    @Override
    public Enumeration<URL> findResources(String name) throws IOException {
        JarIndex idx = this.index;
        if (idx == null || JarIndex.checking()) return super.findResources(name);
        Enumeration<URL> found = idx.findAll(name);
        return found == null ? super.findResources(name) : found;
    }

    /**
     * Open the JDK's own resource stream without polluting HotSpot's process-global
     * {@code JarFileFactory} cache ({@code setUseCaches(false)}), and track handed-out jar/file
     * streams weakly so {@link #close()} closes them exactly as {@code URLClassLoader} does.
     */
    @Override
    public InputStream getResourceAsStream(String name) {
        java.util.Objects.requireNonNull(name);
        URL url = getResource(name);
        if (url == null) return null;
        try {
            URLConnection conn = url.openConnection();
            conn.setUseCaches(false);
            InputStream in = conn.getInputStream();
            if (conn instanceof JarURLConnection || "file".equals(url.getProtocol())) {
                synchronized (openStreams) {
                    openStreams.put(in, null);
                }
            }
            return in;
        } catch (IOException e) {
            return null;
        }
    }

    /** Number of JarFile handles currently cached in {@link #index}'s LRU (0 when none/released). */
    int openJarCount() {
        JarIndex idx = this.index;
        return idx == null ? 0 : idx.openJarCount();
    }

    /**
     * Scale-2: the index was built for the URLs the constructor was given. A URL added later
     * would change {@code URLClassPath}'s order, so the index steps aside for good. (Nothing
     * adds one today; this keeps the answer exact if something does.)
     */
    @Override
    protected void addURL(URL url) {
        if (index != null) {
            try {
                index.close();
            } catch (IOException ignored) {
                // Its single-jar loaders failed to close; lookups already bypass it.
            }
        }
        super.addURL(url);
    }

    /**
     * Scale-2: {@link JarIndex}'s answers given, answers compared ({@code check} mode),
     * mismatches, jars and packages; null without an index.
     */
    public long[] indexStats() {
        return index == null ? null : index.stats();
    }

    private byte[] rewriteClass(byte[] bytes) {
        ClassModel cm = plainClassFile.parse(bytes);
        sandbox.validate(cm);
        Set<String> methods = rewrittenMethods(cm);
        if (methods.isEmpty()) return bytes;
        transformed++;
        String cls = cm.thisClass().asInternalName();
        // Stack maps are regenerated; the hierarchy comes from this loader's cached resolver
        // (the mod, the shims, the JDK), recording every queried type as a rewrite dependency.
        Rewrite.Pass sandboxPass = sandbox.forClass(cm);
        return rewriteClassFile.transformClass(cm, new ClassTransform() {
            @Override
            public void accept(ClassBuilder clb, ClassElement ce) {
                if (ce instanceof MethodModel mm && methods.contains(methodKey(mm))) {
                    String source = cls + "#" + mm.methodName().stringValue();
                    List<Integer> sites = indySites(mm.code().get());
                    int[] next = {0};
                    clb.transformMethod(mm, (mb, me) -> {
                        if (me instanceof CodeModel code) {
                            mb.transformCode(code, (cob, coe) -> rewrite(cob, coe, source, sites, next, sandboxPass));
                        } else {
                            mb.with(me);
                        }
                    });
                } else {
                    clb.with(ce);
                }
            }

            @Override
            public void atEnd(ClassBuilder clb) {
                sandboxPass.finish(clb);
            }
        });
    }

    protected static String methodKey(MethodModel method) {
        return method.methodName().stringValue() + method.methodType().stringValue();
    }

    protected Set<String> rewrittenMethods(ClassModel cm) {
        Set<String> methods = new HashSet<>();
        for (MethodModel mm : cm.methods()) {
            if (mm.code().isEmpty()) continue;
            for (CodeElement e : mm.code().get()) {
                if (e instanceof InvokeInstruction call && fullFields != null && fullFields.routedOwner(call) != null ||
                        e instanceof FieldInstruction fi && rewritesField(fi) ||
                        e instanceof InvokeDynamicInstruction idi && isLambda(idi) || sandbox.needs(e)) {
                    methods.add(methodKey(mm));
                    break;
                }
            }
        }
        return methods;
    }

    private final java.util.concurrent.ConcurrentHashMap<String, Boolean> definesItself =
            new java.util.concurrent.ConcurrentHashMap<>();

    /**
     * H7 adversarial round 2: whether {@code internalName} is not a class of the parent's
     * libraries: a shim, or a class {@link #loadClass} would define from a mod jar (a bundled
     * copy of a library the parent does not serve first).
     */
    private boolean definesItself(String internalName) {
        return definesItself.computeIfAbsent(internalName, name -> {
            if (isShim(name)) return true;
            String path = name + ".class";
            if (childFirst(name)) return findResource(path) != null;
            return getParent().getResource(path) == null && findResource(path) != null;
        });
    }

    public boolean isShim(String name) {
        return fullFields != null ? fullFields.isShim(name) : shims.containsKey(name);
    }

    public <T> ServiceLoader<T> localServices(Class<T> service) {
        return ServiceLoader.load(service, serviceResources);
    }

    boolean rewritesField(FieldInstruction fi) {
        if (fullFields != null) return fullFields.resolve(fi) != null;
        String owner = fi.owner().asInternalName();
        if (fi.opcode() == Opcode.GETFIELD && MutableContainerShim.applies(owner)
                && fi.name().stringValue().equals("items") && fi.typeSymbol().equals(MutableContainerShim.LIST)) {
            return false;
        }
        return shims.containsKey(owner) && !enumConstants.contains(owner + "." + fi.name().stringValue());
    }

    static boolean isLambda(InvokeDynamicInstruction idi) {
        DirectMethodHandleDesc bsm = idi.bootstrapMethod();
        return bsm.owner().descriptorString().equals("Ljava/lang/invoke/LambdaMetafactory;")
                && (bsm.methodName().equals("metafactory") || bsm.methodName().equals("altMetafactory"));
    }

    /**
     * Each invokedynamic's bytecode offset in order, as Decaf's interpreter numbers call
     * sites (the transform visits them in the same order).
     */
    static List<Integer> indySites(CodeModel code) {
        List<Integer> out = new ArrayList<>();
        int at = 0;
        for (CodeElement e : code) {
            if (!(e instanceof Instruction ins)) continue;
            if (ins instanceof InvokeDynamicInstruction) out.add(at);
            int pad = (4 - ((at + 1) % 4)) % 4;
            if (ins instanceof TableSwitchInstruction ts) {
                at += 1 + pad + 12 + 4 * (ts.highValue() - ts.lowValue() + 1);
            } else if (ins instanceof LookupSwitchInstruction ls) {
                at += 1 + pad + 8 + 8 * ls.cases().size();
            } else {
                at += ins.sizeInBytes();
            }
        }
        return out;
    }

    static final DirectMethodHandleDesc LAMBDAS = MethodHandleDesc.ofMethod(
            DirectMethodHandleDesc.Kind.STATIC, ClassDesc.ofInternalName("decaf/rt/Lambdas"), "metafactory",
            MethodTypeDesc.of(CD_CallSite, CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_Object.arrayType()));

    protected void rewrite(CodeBuilder cob, CodeElement coe, String source, List<Integer> sites, int[] next,
            Rewrite.Pass sandboxPass) {
        // A refused constructor can make a local slot unreachable. Keep line numbers.
        if (coe instanceof java.lang.classfile.instruction.LocalVariable ||
                coe instanceof java.lang.classfile.instruction.LocalVariableType) return;
        if (sandbox.rewrite(cob, coe)) {
            if (coe instanceof InvokeDynamicInstruction) next[0]++;
            return;
        }
        if (coe instanceof InvokeInstruction call && fullFields != null) {
            String symbolic = fullFields.routedOwner(call);
            if (symbolic == null) { cob.with(coe); return; }
            var kind = switch (call.opcode()) {
                case INVOKEVIRTUAL -> DirectMethodHandleDesc.Kind.VIRTUAL;
                case INVOKEINTERFACE -> DirectMethodHandleDesc.Kind.INTERFACE_VIRTUAL;
                case INVOKESTATIC -> call.isInterface() ? DirectMethodHandleDesc.Kind.INTERFACE_STATIC : DirectMethodHandleDesc.Kind.STATIC;
                case INVOKESPECIAL -> call.isInterface() ? DirectMethodHandleDesc.Kind.INTERFACE_SPECIAL : DirectMethodHandleDesc.Kind.SPECIAL;
                default -> throw new AssertionError(call.opcode());
            };
            var owner = call.owner().asSymbol();
            var type = call.typeSymbol();
            var target = MethodHandleDesc.ofMethod(kind, owner, call.name().stringValue(), type);
            if (call.opcode() != Opcode.INVOKESTATIC)
                type = type.insertParameterTypes(0, call.opcode() == Opcode.INVOKESPECIAL
                        ? ClassDesc.ofInternalName(source.substring(0, source.lastIndexOf('#'))) : owner);
            var bootstrap = MethodHandleDesc.ofMethod(DirectMethodHandleDesc.Kind.STATIC,
                    ClassDesc.of("decaf.rt.SymbolicCall"), "bootstrap", MethodTypeDesc.of(CD_CallSite,
                            CD_MethodHandles_Lookup, CD_String, CD_MethodType, CD_MethodHandle, CD_String));
            cob.invokedynamic(DynamicCallSiteDesc.of(bootstrap, call.name().stringValue(), type,
                    target, symbolic));
            return;
        }
        if (coe instanceof FieldInstruction fi && fullFields != null) {
            var access = fullFields.resolve(fi);
            if (access == null) cob.with(coe);
            else access.emit(cob);
            return;
        }
        if (coe instanceof FieldInstruction fi && rewritesField(fi)) {
            ClassDesc owner = fi.owner().asSymbol();
            boolean iface = shims.get(fi.owner().asInternalName());
            ClassDesc type = fi.typeSymbol();
            String n = fi.name().stringValue();
            switch (fi.opcode()) {
                case GETSTATIC -> cob.invokestatic(owner, "$g$" + n, MethodTypeDesc.of(type), iface);
                case PUTSTATIC -> cob.invokestatic(owner, "$p$" + n, MethodTypeDesc.of(CD_void, type), iface);
                case GETFIELD -> cob.invokestatic(owner, "$gf$" + n, MethodTypeDesc.of(type, owner), iface);
                case PUTFIELD -> cob.invokestatic(owner, "$pf$" + n, MethodTypeDesc.of(CD_void, owner, type), iface);
                default -> cob.with(coe);
            }
            return;
        }
        if (coe instanceof InvokeDynamicInstruction idi) {
            int site = sites.get(next[0]++);
            if (!isLambda(idi)) {
                cob.with(coe);
                return;
            }
            List<ConstantDesc> args = new ArrayList<>(idi.bootstrapArgs());
            args.add(sandboxPass.lambda(idi, args));
            args.add(source);
            args.add(site);
            args.add(idi.bootstrapMethod().methodName().equals("altMetafactory") ? "alt" : "meta");
            cob.invokedynamic(DynamicCallSiteDesc.of(LAMBDAS, idi.name().stringValue(), idi.typeSymbol(),
                    args.toArray(ConstantDesc[]::new)));
            return;
        }
        cob.with(coe);
    }
}
