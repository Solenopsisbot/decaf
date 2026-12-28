package probe;

import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.FileWriter;
import java.io.PrintStream;
import java.util.ArrayList;
import java.util.List;
import net.fabricmc.api.ModInitializer;

/** What each stream over a standard descriptor does once one of them is closed: run by the JDK, then by a mod. */
public class ConsoleProbe implements ModInitializer {
    interface Step {
        Object run() throws Exception;
    }

    interface Action {
        void run() throws Exception;
    }

    private static final List<String> LOG = new ArrayList<>();

    private static void ask(String name, Step step) {
        String result;
        try {
            result = String.valueOf(step.run());
        } catch (Exception thrown) {
            result = thrown.toString();
        }
        LOG.add(name + " " + result);
    }

    private static void act(String name, Action action) {
        ask(name, () -> {
            action.run();
            return "done";
        });
    }

    private static void close(String how, FileDescriptor descriptor, PrintStream system) {
        var stream = new FileOutputStream(descriptor);
        var other = new FileOutputStream(descriptor);
        var printer = new PrintStream(new FileOutputStream(descriptor));
        act("write", () -> stream.write("a file stream\n".getBytes()));
        system.println("a print stream");
        ask("trouble", system::checkError);
        switch (how) {
            case "stream" -> act("close", stream::close);
            case "pending" -> {
                system.write('p');
                act("close", stream::close);
            }
            case "wrapper" -> act("close", new PrintStream(stream)::close);
            default -> act("close", system::close);
        }
        ask("trouble", system::checkError);
        act("empty", () -> system.write(new byte[0], 0, 0));
        ask("trouble", system::checkError);
        act("one", () -> stream.write('x'));
        act("many", () -> stream.write("xy".getBytes()));
        act("part", () -> stream.write("xy".getBytes(), 1, 1));
        act("none", () -> stream.write(new byte[0]));
        act("null", () -> stream.write(null, 0, 1));
        act("bounds", () -> stream.write(new byte[1], 0, 2));
        act("flush", stream::flush);
        act("other", () -> other.write('x'));
        act("other close", other::close);
        act("again", stream::close);
        act("new", () -> new FileOutputStream(descriptor).write('x'));
        act("new close", () -> new FileOutputStream(descriptor).close());
        act("line", () -> system.println("lost"));
        ask("trouble", system::checkError);
        act("byte", () -> system.write('x'));
        act("bytes", () -> system.write("xy".getBytes()));
        act("format", () -> system.format("%d", 1));
        act("system flush", system::flush);
        act("system close", system::close);
        ask("trouble", system::checkError);
        act("printer", () -> printer.println("lost"));
        ask("trouble", printer::checkError);
    }

    private static List<String> all(String out, String err) {
        close(out, FileDescriptor.out, System.out);
        LOG.add("the other descriptor");
        close(err, FileDescriptor.err, System.err);
        return LOG;
    }

    public static void main(String[] args) throws Exception {
        try (var file = new FileWriter(args[2])) {
            file.write(String.join("\n", all(args[0], args[1])));
        }
    }

    @Override public void onInitialize() {
        String expected = """
@EXPECTED@""";
        String found = String.join("\n", all("@OUT@", "@ERR@"));
        if (!found.equals(expected)) throw new AssertionError(found + "\nJDK:\n" + expected);
    }
}
