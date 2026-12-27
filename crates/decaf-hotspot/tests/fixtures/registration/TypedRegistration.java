package fixture;

import com.mojang.brigadier.CommandDispatcher;
import com.mojang.brigadier.builder.LiteralArgumentBuilder;
import java.util.function.Predicate;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.server.permissions.PermissionCheck;
import net.minecraft.server.permissions.PermissionProviderCheck;

/** Called by the bridge harness with mediated field reads. No command dispatch. */
public final class TypedRegistration {
    private TypedRegistration() {}

    private static void verify(boolean ok) {
        if (!ok) throw new AssertionError("permission registration contract");
    }

    private static LiteralArgumentBuilder<CommandSourceStack> leaf(
            String name, Predicate<CommandSourceStack> requirement) {
        return LiteralArgumentBuilder.<CommandSourceStack>literal(name)
                .requires(requirement)
                .executes(context -> { throw new AssertionError("unexpected execution"); });
    }

    public static PermissionProviderCheck<CommandSourceStack> register(
            CommandDispatcher<CommandSourceStack> dispatcher,
            PermissionCheck gamemasters, PermissionCheck admins, PermissionCheck owners) {
        PermissionProviderCheck<CommandSourceStack> a = Commands.hasPermission(gamemasters);
        PermissionProviderCheck<CommandSourceStack> c = Commands.hasPermission(admins);
        PermissionProviderCheck<CommandSourceStack> d = Commands.hasPermission(owners);
        // The factory allocates on every call: one check, another object.
        PermissionProviderCheck<CommandSourceStack> again = Commands.hasPermission(gamemasters);
        verify(again != null && again != a && again != c && again != d);
        verify(a != null && c != null && d != null && a != c && a != d && c != d);
        Record record = a;
        Predicate<CommandSourceStack> erased = a;
        verify(record == (Object) erased && record.getClass() == PermissionProviderCheck.class);
        var two = leaf("contracttwo", erased).then(leaf("admin", c));
        var four = leaf("contractfour", d).then(leaf("gm", a));
        verify(two.getRequirement() == a && four.getRequirement() == d);
        verify(dispatcher.register(two).getRequirement() == a);
        verify(dispatcher.register(four).getRequirement() == d);
        verify(dispatcher.register(leaf("contractagain", again)).getRequirement() == again);
        // The returned node has a different requirement from the surviving one.
        verify(dispatcher.register(leaf("contractfour", a)).getRequirement() == a);
        dispatcher.register(leaf("contractand", a.and(c)));
        dispatcher.register(leaf("contractor", a.or(c)));
        dispatcher.register(leaf("contractnegate", a.negate()));
        dispatcher.register(leaf("contractnull", null));
        return a;
    }

    // Each call must fail at its routed member. No supplier or source exists.
    public static void unsupported(PermissionProviderCheck<CommandSourceStack> p,
            PermissionCheck check, int probe) {
        Predicate<CommandSourceStack> erased = p;
        switch (probe) {
            case 0 -> Commands.hasPermission(check);
            case 1 -> new PermissionProviderCheck<CommandSourceStack>(check);
            case 2 -> p.test();
            case 3 -> p.test((CommandSourceStack) null);
            case 4 -> erased.test(null);
            case 5 -> p.negate().test(null);
            case 6 -> p.and(p).test(null);
            case 7 -> p.or(p).test(null);
            case 8 -> p.equals(p);
            case 9 -> p.hashCode();
            case 10 -> p.toString();
            case 11 -> Commands.hasPermission(null);
            case 12 -> p.equals(null);
            // Another object on the same check. The game's record says equal, the shim can't.
            case 13 -> p.equals(Commands.hasPermission(check));
            default -> throw new AssertionError("bad probe");
        }
        throw new AssertionError("unproven answer escaped " + probe);
    }
}
