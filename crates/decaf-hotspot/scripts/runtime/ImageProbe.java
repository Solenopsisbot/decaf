import java.lang.module.ModuleFinder;
import java.nio.charset.Charset;
import java.nio.file.spi.FileSystemProvider;
import java.security.Security;
import java.time.Month;
import java.time.format.TextStyle;
import java.util.*;
import javax.imageio.ImageIO;
import javax.script.ScriptEngineManager;
import javax.tools.ToolProvider;

public final class ImageProbe {
    public static void main(String[] args) {
        System.out.println(Month.JANUARY.getDisplayName(TextStyle.FULL, Locale.GERMANY));
        System.out.println(Charset.isSupported("IBM942"));
        System.out.println(Charset.availableCharsets().keySet());
        System.out.println(ToolProvider.getSystemJavaCompiler().getClass().getName());
        // The complete module and provider catalogs cover services outside this probe's APIs.
        ModuleLayer.boot().modules().stream().map(Module::getName).sorted().forEach(System.out::println);
        ModuleFinder.ofSystem().findAll().stream().map(m -> m.descriptor()).sorted()
            .forEach(d -> {
                System.out.println(d.name());
                d.provides().stream().sorted().forEach(System.out::println);
            });
        FileSystemProvider.installedProviders().forEach(p -> System.out.println(p.getScheme()));
        for (var p : Security.getProviders()) {
            System.out.println(p.getName());
            p.getServices().stream().map(s -> s.getType() + "." + s.getAlgorithm()).sorted()
                .forEach(System.out::println);
        }
        new ScriptEngineManager().getEngineFactories().forEach(f -> System.out.println(f.getNames()));
        System.out.println(new TreeSet<>(Arrays.asList(ImageIO.getReaderFormatNames())));
        System.out.println(new TreeSet<>(Arrays.asList(ImageIO.getWriterFormatNames())));
    }
}
