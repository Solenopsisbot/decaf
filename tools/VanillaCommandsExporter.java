package dev.horizonlab.parity;

import com.mojang.brigadier.tree.CommandNode;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.commands.CommandSourceStack;
import net.minecraft.commands.Commands;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;

/**
 * Exports the names of the root commands a vanilla 26.3 server's dispatcher holds before any mod
 * registers (H10 in-game round 4, docs/hotspot/mod-integration.md, "The dispatcher starts without
 * vanilla's commands"), for one {@code CommandSelection}: {@code DEDICATED} (a dedicated server)
 * or {@code INTEGRATED} (a single player world's server; r5 re-review B4: it adds
 * {@code publish} and {@code unpublish} and has none of the dedicated server's own, such as
 * {@code op} and {@code stop}). It builds them exactly as the game does:
 * {@code new Commands(selection, context)}, whose constructor registers every vanilla command
 * of that selection, then reads the root's children in the dispatcher's own order. Run it against
 * the player's own 26.3 server jar and its libraries ({@code generate_vanilla_commands.py}):
 * {@code VanillaCommandsExporter <out> <DEDICATED|INTEGRATED>}.
 */
public final class VanillaCommandsExporter {
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var selection = Commands.CommandSelection.valueOf(args[1]);
        var context = Commands.createValidationContext(VanillaRegistries.createWorldLookup());
        var dispatcher = new Commands(selection, context).getDispatcher();
        List<String> names = new ArrayList<>();
        for (CommandNode<CommandSourceStack> node : dispatcher.getRoot().getChildren()) {
            names.add(node.getName());
        }
        Files.write(Path.of(args[0]), names, StandardCharsets.UTF_8);
    }
}
