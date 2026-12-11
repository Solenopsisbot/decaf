import java.io.PrintStream;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;

public final class Capture {
    public static void main(String[] args) {
        PrintStream out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        out.println(demo.Probe.rows());
        out.println(demo.Probe.holders());
    }
}
