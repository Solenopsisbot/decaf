package decaf.rt.mixin.impl;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import decaf.rt.mixin.Weaving;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;

/**
 * Driver B1 probe: exercises {@code Configs.shimStaticAccessor} directly with configs containing
 * {@code plugin}, {@code refmap}, {@code parent}, and plain configs.
 */
public final class ConfigsShimStaticAccessorProbe {
    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    public static void main(String[] args) throws Exception {
        ClassLoader cl = ConfigsShimStaticAccessorProbe.class.getClassLoader();
        URLClassLoader ucl = new URLClassLoader(new URL[0], cl);
        Service.loader = ucl;
        Weaving.Owners owners = new Weaving.Owners() {
            @Override public int owner(String name) { return Weaving.MOD; }
            @Override public boolean isLoaded(String name) { return false; }
            @Override public boolean shimStaticAccessor(String name, byte[] mixin) { return mixin != null && mixin.length > 0; }
        };
        Configs configs = new Configs(ucl, new URL[0], owners, "SERVER");
        Method shimStaticAccessor = Configs.class.getDeclaredMethod(
                "shimStaticAccessor", JsonObject.class, String.class);
        shimStaticAccessor.setAccessible(true);

        // Use a real class visible on the probe classpath so Service.classBytes succeeds.
        String sampleClass = "demo.SampleBeaconMixin";

        // Negative twin: plain config (no plugin, no refmap, no parent) delegates to owners.
        JsonObject plain = JsonParser.parseString(
                "{\"required\":true,\"package\":\"demo\",\"mixins\":[\"SampleBeaconMixin\"]}").getAsJsonObject();
        check((boolean) shimStaticAccessor.invoke(configs, plain, sampleClass),
                "plain config must be admitted by Configs.shimStaticAccessor");

        // Offending 1 (Driver B1 reviewer's smallest input): config with "plugin" must be rejected
        // (a plugin can supply a refmap via getRefMapperConfig()).
        JsonObject withPlugin = JsonParser.parseString(
                "{\"required\":true,\"package\":\"demo\",\"plugin\":\"demo.RefmapPlugin\",\"mixins\":[\"SampleBeaconMixin\"]}")
                .getAsJsonObject();
        check(!(boolean) shimStaticAccessor.invoke(configs, withPlugin, sampleClass),
                "Driver B1: config with plugin must be rejected by Configs.shimStaticAccessor");

        // Offending 2: config with "refmap" must be rejected.
        JsonObject withRefmap = JsonParser.parseString(
                "{\"required\":true,\"package\":\"demo\",\"refmap\":\"demo.refmap.json\",\"mixins\":[\"SampleBeaconMixin\"]}")
                .getAsJsonObject();
        check(!(boolean) shimStaticAccessor.invoke(configs, withRefmap, sampleClass),
                "config with refmap must be rejected by Configs.shimStaticAccessor");

        // Offending 3: config with "parent" must be rejected.
        JsonObject withParent = JsonParser.parseString(
                "{\"required\":true,\"package\":\"demo\",\"parent\":\"base.mixins.json\",\"mixins\":[\"SampleBeaconMixin\"]}")
                .getAsJsonObject();
        check(!(boolean) shimStaticAccessor.invoke(configs, withParent, sampleClass),
                "config with parent must be rejected by Configs.shimStaticAccessor");

        System.out.println("configs shimStaticAccessor checked");
    }
}
