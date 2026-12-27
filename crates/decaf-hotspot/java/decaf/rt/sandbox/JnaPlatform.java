package decaf.rt.sandbox;

import decaf.rt.Driver;
import decaf.rt.ModClassLoader;
import decaf.rt.fabric.IMBlockerVersion;
import java.io.IOException;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;

/**
 * M1 (docs/hotspot/sandbox.md, "JNA's platform checks"): the two {@code com.sun.jna.Platform}
 * checks IMBlocker 7.3.4's Mixin plugin and client config make, answered by running the real ones.
 *
 * <p>JNA stays {@link LibraryPolicy.Family#REFUSE}. This applies to the released plugin with
 * unchanged bytes, inside its own plugin window, and to the constructors of the two config classes
 * the released client initializer builds ({@link #startup}), and only when the parent class path
 * supplies the {@code Platform} of Minecraft 26.3's own JNA. On 64-bit x86 Linux that class's initializer
 * reads four system properties and looks up {@code java.nio.Buffer}, within its own methods. It
 * writes no property, opens no file and loads no native library. Some other branches do, so any
 * other system is refused as before.
 *
 * <p>The answer is exact but still counted. The plugin goes on to read the client's protocol
 * version and to fill a mutable companion list, and neither is established here. So this alone
 * leaves the selection globally uncertain; {@code Decisions.settleExact} needs the rest. The count
 * is file-inert for the reason above. An answer to the config is counted too, and is no input of
 * the plugin's decisions.
 */
final class JnaPlatform {
    private JnaPlatform() {}

    static final String OWNER = "com/sun/jna/Platform";
    /** {@link AsyncFiles#watched}, so the loader records which bytes it defined. */
    static final String PLUGIN = "io.github.reserveword.imblocker.common.IMBlockerMixinPlugin";
    private static final String PLUGIN_SHA256 =
            "04d88270797f0c08cfd1452a6504ff107031670269cc455da8d9c80c940ef794";
    /** The {@code client} entrypoint, unwoven. */
    private static final String ENTRY = "io.github.reserveword.imblocker.IMBlocker";
    private static final String ENTRY_SHA256 =
            "0a40b0e82fb6c1ab2f8e9ba13894d4a5065ac257d309557fd6b15dffd2556574";
    private static final String CONFIG = "io.github.reserveword.imblocker.common.IMBlockerAutoConfig";
    /**
     * As sponge-mixin 0.17.5 writes it after the plugin's {@code postApply} on Linux, which removes the
     * field {@code windowsCompatibilitySettings} and changes no method. The jar's own bytes, another
     * plugin answer or another Mixin's edit is a different class.
     */
    private static final String CONFIG_WOVEN_SHA256 =
            "86406180bcf1f45ddd2841703904e7e382dd99f26e7ac790971b838b58fed2cb";
    private static final String BASIC = CONFIG + "$BasicSettings";
    private static final String BASIC_SHA256 =
            "b9e14f1ae94c12bb0414f50b1325f0aa54f2a993ad44c27c0774f707ddc932e5";
    /** From {@code net.java.dev.jna:jna:5.17.0}, the version 26.3's client manifest names. */
    private static final String PLATFORM_SHA256 =
            "1a65a31a480f0a38b46fccae47f586c378cc4931d44cb887491de6085b7fd1dc";

    private static final StackWalker WALKER = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE);

    private static volatile Class<?> pinned;

    /** The classes whose defined bytes the loader records for {@link #exact}. */
    static boolean watched(String binaryName) {
        return switch (binaryName) {
            case PLUGIN, ENTRY, CONFIG, BASIC -> true;
            default -> false;
        };
    }

    /** Whether the real member's answer is Fabric's for this call. Never initializes the class. */
    static boolean exact(Class<?> caller, String name, String desc) {
        var loader = Driver.loader;
        if (!desc.equals("()Z") || !name.equals("isWindows") && !name.equals("isLinux")) return false;
        if (loader == null || caller.getClassLoader() != loader) return false;
        boolean plugin = caller.getName().equals(PLUGIN);
        if (plugin ? !PluginCalls.inWindow() || !PLUGIN_SHA256.equals(loader.sourceDigest(PLUGIN))
                : !startup(loader, caller, name)) return false;
        if (InlineExecutor.inTask() || !LibraryPolicy.library(OWNER)) return false;
        if (!inputsMatch() || !SystemProperties.jnaInputsUnchanged(loader)) return false;
        return pinned != null || pin(loader);
    }

    /**
     * Whether {@code caller} is one of the two config classes running its own constructor inside
     * {@code IMBlocker.onInitializeClient}, on a client launch of the pinned 26.3 jar.
     *
     * <p>{@code BasicSettings} asks {@code isWindows} for a default and {@code IMBlockerAutoConfig}
     * asks both to pick its platform's settings object. Neither goes on to JNA. The same class's
     * {@code isIngameIMEEnabled}, a config built elsewhere, and {@code IMManager}, {@code FocusManager}
     * and {@code RimeAsciiModeManager}, which reach the desktop, stay refused. Gson builds a second
     * {@code BasicSettings} itself when the config file exists, so its constructor need not be
     * called by the other one.
     */
    private static boolean startup(ModClassLoader loader, Class<?> caller, String name) {
        String type = caller.getName();
        if (!type.equals(CONFIG) && !(type.equals(BASIC) && name.equals("isWindows"))) return false;
        if (PluginCalls.inWindow() || !IMBlockerVersion.pinnedClient(loader)
                || !BASIC_SHA256.equals(loader.sourceDigest(BASIC))
                || !CONFIG_WOVEN_SHA256.equals(loader.wovenDigest(CONFIG))
                || !ENTRY_SHA256.equals(loader.sourceDigest(ENTRY))) return false;
        return WALKER.walk(frames -> {
            var mods = frames.filter(f -> !f.getClassName().startsWith("decaf.rt.")
                    && !f.getClassName().startsWith("java.lang.invoke.")).iterator();
            if (!mods.hasNext()) return false;
            var site = mods.next();
            if (site.getDeclaringClass() != caller || !site.getMethodName().equals("<init>")) return false;
            while (mods.hasNext()) {
                var frame = mods.next();
                if (frame.getClassName().equals(ENTRY) && frame.getMethodName().equals("onInitializeClient")
                        && frame.getDeclaringClass().getClassLoader() == loader) return true;
            }
            return false;
        });
    }

    private static boolean pin(ClassLoader loader) {
        try {
            Class<?> type = Class.forName(OWNER.replace('/', '.'), false, loader);
            if (type.getClassLoader() != JnaPlatform.class.getClassLoader()) return false;
            try (var in = type.getResourceAsStream("Platform.class")) {
                if (in == null || !PLATFORM_SHA256.equals(Sha256.hex(in.readAllBytes()))) return false;
            }
            pinned = type;
            return true;
        } catch (ClassNotFoundException | IOException | LinkageError unverified) {
            return false;
        }
    }

    private static boolean inputsMatch() {
        String vm = System.getProperty("java.vm.name");
        return "Linux".equals(System.getProperty("os.name")) && "amd64".equals(System.getProperty("os.arch"))
                && vm != null && vm.endsWith("64-Bit Server VM") && System.getProperty("jna.prefix") == null;
    }

    /** Count the call, then run the real member. What its initializer throws is the answer too. */
    static boolean answer(String name, String desc) throws Throwable {
        Boundary.countInert(OWNER, name, desc);
        boolean answer = (boolean) MethodHandles.publicLookup()
                .findStatic(pinned, name, MethodType.methodType(boolean.class)).invokeExact();
        // Only the plugin's own answers are inputs of its decisions (Decisions.settleExact).
        if (PluginCalls.inWindow()) PluginCalls.exact("platform");
        return answer;
    }
}
