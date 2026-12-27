//! A source-built Fabric jar registers Brigadier commands the way real server
//! mods do, and its `executes` callbacks run with the arguments the game
//! parsed.
//!
//! The Brigadier, game and loader classes are compiled as stubs so `javac`
//! accepts the mod, but only the mod's own classes go into the jar: the native
//! host answers the API classes, exactly as it does for a real jar.

#[path = "support/scratch.rs"]
mod scratch;

use horizon_native_java::{
    ExecutionBudget, NativeJar, StdHost,
    brigadier::{
        ArgumentKind, CommandArgument, CommandInvocation, CommandMessage, CommandOutcome,
        CommandSource, CommandText, MessageKind, NodeKind, Requirement,
    },
    events::{EventContext, EventFacade, EventFiring, FacadePlayer, GameEvent},
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use zip::write::SimpleFileOptions;

const STUBS: &[(&str, &str)] = &[
    (
        "net/fabricmc/fabric/api/client/command/v2/ClientCommandRegistrationCallback.java",
        "package net.fabricmc.fabric.api.client.command.v2;
         public interface ClientCommandRegistrationCallback {
           net.fabricmc.fabric.api.event.Event<ClientCommandRegistrationCallback> EVENT = null;
           void register(com.mojang.brigadier.CommandDispatcher<Object> d,
             net.minecraft.commands.CommandBuildContext c); }",
    ),
    (
        "net/fabricmc/fabric/api/client/networking/v1/ClientPlayConnectionEvents.java",
        "package net.fabricmc.fabric.api.client.networking.v1;
         public class ClientPlayConnectionEvents {
           public static net.fabricmc.fabric.api.event.Event<Join> JOIN;
           public interface Join { void onPlayReady(net.minecraft.client.multiplayer.ClientPacketListener listener,
             net.fabricmc.fabric.api.networking.v1.PacketSender sender, net.minecraft.client.Minecraft client); } }",
    ),
    (
        "net/minecraft/client/multiplayer/ClientPacketListener.java",
        "package net.minecraft.client.multiplayer; public class ClientPacketListener {}",
    ),
    (
        "net/minecraft/client/Minecraft.java",
        "package net.minecraft.client; public class Minecraft {
           public net.minecraft.client.player.LocalPlayer player; }",
    ),
    (
        "net/minecraft/client/player/LocalPlayer.java",
        "package net.minecraft.client.player; public class LocalPlayer extends net.minecraft.world.entity.Entity {}",
    ),
    (
        "net/fabricmc/fabric/api/networking/v1/PacketSender.java",
        "package net.fabricmc.fabric.api.networking.v1; public interface PacketSender {}",
    ),
    (
        "com/mojang/brigadier/tree/RootCommandNode.java",
        "package com.mojang.brigadier.tree; public class RootCommandNode<S> extends CommandNode<S> {}",
    ),
    (
        "com/mojang/brigadier/tree/CommandNode.java",
        "package com.mojang.brigadier.tree; public class CommandNode<S> {
           public CommandNode<S> getChild(String name) { return null; } }",
    ),
    (
        "net/fabricmc/fabric/api/event/Event.java",
        "package net.fabricmc.fabric.api.event;\n\
         public abstract class Event<T> { public void register(T listener) {} }",
    ),
    (
        "net/fabricmc/fabric/api/command/v2/CommandRegistrationCallback.java",
        "package net.fabricmc.fabric.api.command.v2;\n\
         public interface CommandRegistrationCallback {\n\
           net.fabricmc.fabric.api.event.Event<CommandRegistrationCallback> EVENT = null;\n\
           void register(com.mojang.brigadier.CommandDispatcher<net.minecraft.commands.CommandSourceStack> d,\n\
             net.minecraft.commands.CommandBuildContext c, net.minecraft.commands.Commands.CommandSelection s); }",
    ),
    (
        "com/mojang/brigadier/CommandDispatcher.java",
        "package com.mojang.brigadier;\n\
         public class CommandDispatcher<S> {\n\
           public com.mojang.brigadier.tree.RootCommandNode<S> getRoot() { return null; }
           public com.mojang.brigadier.tree.LiteralCommandNode<S> register(\n\
             com.mojang.brigadier.builder.LiteralArgumentBuilder<S> b) { return null; } }",
    ),
    (
        "com/mojang/brigadier/Command.java",
        "package com.mojang.brigadier;\n\
         public interface Command<S> { int run(com.mojang.brigadier.context.CommandContext<S> c)\n\
           throws com.mojang.brigadier.exceptions.CommandSyntaxException; }",
    ),
    (
        "com/mojang/brigadier/exceptions/CommandSyntaxException.java",
        "package com.mojang.brigadier.exceptions;\n\
         public class CommandSyntaxException extends Exception {}",
    ),
    (
        "com/mojang/brigadier/context/CommandContext.java",
        "package com.mojang.brigadier.context;\n\
         public class CommandContext<S> { public S getSource() { return null; } }",
    ),
    (
        "com/mojang/brigadier/tree/LiteralCommandNode.java",
        "package com.mojang.brigadier.tree;\n\
         public class LiteralCommandNode<S> {}",
    ),
    (
        "com/mojang/brigadier/builder/ArgumentBuilder.java",
        "package com.mojang.brigadier.builder;\n\
         public abstract class ArgumentBuilder<S, T extends ArgumentBuilder<S, T>> {\n\
           public T then(ArgumentBuilder<S, ?> a) { return null; }\n\
           public T executes(com.mojang.brigadier.Command<S> c) { return null; }\n\
           public T requires(java.util.function.Predicate<S> p) { return null; } }",
    ),
    (
        "com/mojang/brigadier/builder/LiteralArgumentBuilder.java",
        "package com.mojang.brigadier.builder;\n\
         public class LiteralArgumentBuilder<S> extends ArgumentBuilder<S, LiteralArgumentBuilder<S>> {
           public static <S> LiteralArgumentBuilder<S> literal(String name) { return null; } }",
    ),
    (
        "com/mojang/brigadier/builder/RequiredArgumentBuilder.java",
        "package com.mojang.brigadier.builder;\n\
         public class RequiredArgumentBuilder<S, T> extends ArgumentBuilder<S, RequiredArgumentBuilder<S, T>> {}",
    ),
    (
        "com/mojang/brigadier/arguments/ArgumentType.java",
        "package com.mojang.brigadier.arguments;\n\
         public interface ArgumentType<T> {}",
    ),
    (
        "com/mojang/brigadier/arguments/IntegerArgumentType.java",
        "package com.mojang.brigadier.arguments;\n\
         public class IntegerArgumentType implements ArgumentType<Integer> {\n\
           public static IntegerArgumentType integer(int min, int max) { return null; }\n\
           public static int getInteger(com.mojang.brigadier.context.CommandContext<?> c, String n) { return 0; } }",
    ),
    (
        "com/mojang/brigadier/arguments/StringArgumentType.java",
        "package com.mojang.brigadier.arguments;\n\
         public class StringArgumentType implements ArgumentType<String> {\n\
           public static StringArgumentType word() { return null; }\n\
           public static String getString(com.mojang.brigadier.context.CommandContext<?> c, String n) { return null; } }",
    ),
    (
        "net/minecraft/commands/CommandBuildContext.java",
        "package net.minecraft.commands;\npublic interface CommandBuildContext {}",
    ),
    (
        "net/minecraft/commands/Commands.java",
        "package net.minecraft.commands;\n\
         import com.mojang.brigadier.builder.*;\n\
         import net.minecraft.server.permissions.*;\n\
         public class Commands {\n\
           public static final PermissionCheck LEVEL_GAMEMASTERS = null;\n\
           public enum CommandSelection { ALL, DEDICATED, INTEGRATED }\n\
           public static LiteralArgumentBuilder<CommandSourceStack> literal(String s) { return null; }\n\
           public static <T> RequiredArgumentBuilder<CommandSourceStack, T> argument(String s,\n\
             com.mojang.brigadier.arguments.ArgumentType<T> t) { return null; }\n\
           public static <T> PermissionProviderCheck<T> hasPermission(PermissionCheck c) { return null; } }",
    ),
    (
        "net/minecraft/commands/CommandSourceStack.java",
        "package net.minecraft.commands;\n\
         public class CommandSourceStack {\n\
           public void sendSuccess(java.util.function.Supplier<net.minecraft.network.chat.Component> s, boolean b) {}\n\
           public void sendSystemMessage(net.minecraft.network.chat.Component c) {}\n\
           public net.minecraft.server.permissions.PermissionSet permissions() { return null; }\n\
           public net.minecraft.server.level.ServerPlayer getPlayerOrException()\n\
             throws com.mojang.brigadier.exceptions.CommandSyntaxException { return null; }\n\
           public Object registryAccess() { return null; } }",
    ),
    (
        "net/minecraft/server/permissions/PermissionCheck.java",
        "package net.minecraft.server.permissions;\npublic interface PermissionCheck {}",
    ),
    (
        "net/minecraft/server/permissions/PermissionProviderCheck.java",
        "package net.minecraft.server.permissions;\n\
         public final class PermissionProviderCheck<T> implements java.util.function.Predicate<T> {\n\
           public boolean test(T t) { return false; } }",
    ),
    (
        "net/minecraft/server/permissions/Permission.java",
        "package net.minecraft.server.permissions;\npublic interface Permission {}",
    ),
    (
        "net/minecraft/server/permissions/Permissions.java",
        "package net.minecraft.server.permissions;\n\
         public class Permissions { public static final Permission COMMANDS_MODERATOR = null; }",
    ),
    (
        "net/minecraft/server/permissions/PermissionSet.java",
        "package net.minecraft.server.permissions;\n\
         public interface PermissionSet { boolean hasPermission(Permission p); }",
    ),
    (
        "net/minecraft/network/chat/Component.java",
        "package net.minecraft.network.chat;\n\
         public interface Component { static MutableComponent literal(String s) { return null; }\n\
           static MutableComponent translatable(String k, Object... args) { return null; } }",
    ),
    (
        "net/minecraft/network/chat/MutableComponent.java",
        "package net.minecraft.network.chat;\n\
         public class MutableComponent implements Component {\n\
           public MutableComponent withStyle(net.minecraft.ChatFormatting f) { return this; }\n\
           public MutableComponent append(Component c) { return this; }\n\
           public MutableComponent append(String s) { return this; } }",
    ),
    (
        "net/minecraft/ChatFormatting.java",
        "package net.minecraft;\npublic enum ChatFormatting { AQUA, GOLD, BOLD }",
    ),
    (
        "net/minecraft/world/entity/Entity.java",
        "package net.minecraft.world.entity;\n\
         public class Entity { public int getId() { return 0; } }",
    ),
    (
        "net/minecraft/server/level/ServerPlayer.java",
        "package net.minecraft.server.level;\n\
         public class ServerPlayer extends net.minecraft.world.entity.Entity {\n\
           public String getScoreboardName() { return null; } }",
    ),
    (
        "net/minecraft/commands/arguments/EntityArgument.java",
        "package net.minecraft.commands.arguments;\n\
         import com.mojang.brigadier.context.CommandContext;\n\
         import com.mojang.brigadier.exceptions.CommandSyntaxException;\n\
         import net.minecraft.commands.CommandSourceStack;\n\
         import net.minecraft.server.level.ServerPlayer;\n\
         import net.minecraft.world.entity.Entity;\n\
         import java.util.Collection;\n\
         public class EntityArgument implements com.mojang.brigadier.arguments.ArgumentType<Object> {\n\
           public static EntityArgument entity() { return null; }\n\
           public static EntityArgument entities() { return null; }\n\
           public static EntityArgument player() { return null; }\n\
           public static EntityArgument players() { return null; }\n\
           public static Entity getEntity(CommandContext<CommandSourceStack> c, String n) throws CommandSyntaxException { return null; }\n\
           public static Collection<? extends Entity> getEntities(CommandContext<CommandSourceStack> c, String n) throws CommandSyntaxException { return null; }\n\
           public static Collection<? extends Entity> getOptionalEntities(CommandContext<CommandSourceStack> c, String n) throws CommandSyntaxException { return null; }\n\
           public static ServerPlayer getPlayer(CommandContext<CommandSourceStack> c, String n) throws CommandSyntaxException { return null; }\n\
           public static Collection<ServerPlayer> getPlayers(CommandContext<CommandSourceStack> c, String n) throws CommandSyntaxException { return null; }\n\
           public static Collection<ServerPlayer> getOptionalPlayers(CommandContext<CommandSourceStack> c, String n) throws CommandSyntaxException { return null; } }",
    ),
];

/// `/greet <count> <name>` (operators, a level check), `/whoami` (a `requires`
/// lambda at moderator level) and `/boom`, whose body reaches past the façade.
const MOD: &str = r#"
package demo;
import com.mojang.brigadier.arguments.IntegerArgumentType;
import com.mojang.brigadier.arguments.StringArgumentType;
import net.fabricmc.fabric.api.command.v2.CommandRegistrationCallback;
import net.minecraft.commands.Commands;
import net.minecraft.network.chat.Component;
import net.minecraft.server.permissions.Permissions;
public final class CmdMod {
  public static int greeted;
  public void onInitialize() {
    CommandRegistrationCallback.EVENT.register((dispatcher, context, selection) -> {
      dispatcher.register(Commands.literal("greet")
        .requires(Commands.hasPermission(Commands.LEVEL_GAMEMASTERS))
        .then(Commands.argument("count", IntegerArgumentType.integer(1, 64))
          .then(Commands.argument("name", StringArgumentType.word())
            .executes(ctx -> {
              int count = IntegerArgumentType.getInteger(ctx, "count");
              String name = StringArgumentType.getString(ctx, "name");
              greeted += count;
              ctx.getSource().sendSuccess(() -> Component.literal("Hello " + name + " x" + count), true);
              return count * 10;
            }))));
      dispatcher.register(Commands.literal("whoami")
        .requires(source -> source.permissions().hasPermission(Permissions.COMMANDS_MODERATOR))
        .executes(ctx -> {
          String name = ctx.getSource().getPlayerOrException().getScoreboardName();
          // Styled, with a translated sibling that takes arguments.
          ctx.getSource().sendSystemMessage(Component.literal("You are ")
            .append(Component.literal(name).withStyle(net.minecraft.ChatFormatting.AQUA))
            .append(", greeted " + greeted)
            .append(Component.translatable("demo.times", greeted, name).withStyle(net.minecraft.ChatFormatting.GOLD)));
          return 1;
        }));
      dispatcher.register(Commands.literal("boom").executes(ctx -> {
        ctx.getSource().registryAccess();
        return 1;
      }));
      // Entity selectors, read the way jars read them (carryon's `/carryon clear <target>`).
      dispatcher.register(Commands.literal("sel")
        .then(Commands.argument("targets", net.minecraft.commands.arguments.EntityArgument.entities())
          .executes(ctx -> net.minecraft.commands.arguments.EntityArgument.getEntities(ctx, "targets").size())));
      dispatcher.register(Commands.literal("opt")
        .then(Commands.argument("targets", net.minecraft.commands.arguments.EntityArgument.entities())
          .executes(ctx -> net.minecraft.commands.arguments.EntityArgument.getOptionalEntities(ctx, "targets").size())));
      dispatcher.register(Commands.literal("one")
        .then(Commands.argument("target", net.minecraft.commands.arguments.EntityArgument.entity())
          .executes(ctx -> {
            net.minecraft.commands.arguments.EntityArgument.getEntity(ctx, "target");
            return 1;
          })));
      dispatcher.register(Commands.literal("who")
        .then(Commands.argument("targets", net.minecraft.commands.arguments.EntityArgument.players())
          .executes(ctx -> {
            String names = "";
            java.util.Collection<net.minecraft.server.level.ServerPlayer> players =
              net.minecraft.commands.arguments.EntityArgument.getPlayers(ctx, "targets");
            for (net.minecraft.server.level.ServerPlayer player : players) names += player.getScoreboardName() + ";";
            String line = names;
            ctx.getSource().sendSuccess(() -> Component.literal(line), false);
            return players.size();
          })));
      dispatcher.register(Commands.literal("me")
        .then(Commands.argument("target", net.minecraft.commands.arguments.EntityArgument.players())
          .executes(ctx -> {
            net.minecraft.commands.arguments.EntityArgument.getPlayer(ctx, "target");
            return 1;
          })));
      dispatcher.register(Commands.literal("selp")
        .then(Commands.argument("targets", net.minecraft.commands.arguments.EntityArgument.entities())
          .executes(ctx -> net.minecraft.commands.arguments.EntityArgument.getPlayers(ctx, "targets").size())));
    });
  }
}
"#;

fn scratch(name: &str) -> scratch::Scratch {
    let root = scratch::Scratch::new(&format!("brigadier-{name}"));
    fs::create_dir_all(&root).unwrap();
    root
}

/// The mod compiled against the stubs, its own classes packed with a
/// `fabric.mod.json`. `None` without a Java toolchain.
fn build_jar(root: &Path) -> Option<PathBuf> {
    build_entry(root, MOD, "main")
}

fn build_entry(root: &Path, source: &str, kind: &str) -> Option<PathBuf> {
    let src = root.join("src");
    let classes = root.join("classes");
    let mut paths = Vec::new();
    for (path, text) in STUBS.iter().chain([("demo/CmdMod.java", source)].iter()) {
        let file = src.join(path);
        fs::create_dir_all(file.parent()?).ok()?;
        fs::write(&file, text).ok()?;
        paths.push(file);
    }
    fs::create_dir_all(&classes).ok()?;
    let javac = std::env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into());
    let status = Command::new(javac)
        .args(["--release", "17", "-d"])
        .arg(&classes)
        .args(&paths)
        .status()
        .ok()?;
    assert!(status.success(), "javac failed");
    let jar_path = root.join("mod.jar");
    let mut zip = zip::ZipWriter::new(fs::File::create(&jar_path).ok()?);
    zip.start_file("fabric.mod.json", SimpleFileOptions::default())
        .ok()?;
    let metadata = serde_json::json!({
        "schemaVersion": 1, "id": "cmd_mod", "version": "1.0",
        "entrypoints": { (kind): ["demo.CmdMod"] }
    });
    zip.write_all(metadata.to_string().as_bytes()).ok()?;
    for entry in fs::read_dir(classes.join("demo")).ok()? {
        let path = entry.ok()?.path();
        let name = format!("demo/{}", path.file_name()?.to_string_lossy());
        zip.start_file(name, SimpleFileOptions::default()).ok()?;
        zip.write_all(&fs::read(&path).ok()?).ok()?;
    }
    zip.finish().ok()?;
    Some(jar_path)
}

fn budget() -> ExecutionBudget {
    ExecutionBudget::within(Duration::from_secs(5))
}

const ANA: u128 = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef;

fn facade() -> Arc<EventFacade> {
    // The game's rules, as the mod reads them from the level (`sendSuccess` asks
    // `sendCommandFeedback` for a player's source).
    let mut server = horizon_native_java::ServerFacts::default();
    server.game_rules.insert(
        "send_command_feedback".into(),
        horizon_native_java::GameRuleValue::Bool(true),
    );
    Arc::new(EventFacade {
        server: Arc::new(server),
        dedicated: true,
        players: vec![
            FacadePlayer {
                uuid: ANA,
                name: "Ana".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(7),
                session: 0,
                life: 0,
            },
            FacadePlayer {
                uuid: BOB,
                name: "Bob".into(),
                level: Some("minecraft:overworld".into()),
                entity_id: Some(8),
                session: 0,
                life: 0,
            },
        ],
        ..EventFacade::default()
    })
}

fn source(level: u8, player: Option<u128>) -> CommandSource {
    CommandSource {
        name: if player.is_some() { "Ana" } else { "Server" }.into(),
        level,
        player,
        dimension: Some("minecraft:overworld".into()),
    }
}

#[test]
fn a_registration_callback_builds_a_typed_tree_and_its_commands_run() {
    let root = scratch("fabric");
    let Some(jar_path) = build_jar(&root) else {
        eprintln!("skipped: no javac");
        return;
    };
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = StdHost::new();
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();

    // The registration is a listener of the command-tree build.
    let listeners: Vec<_> = host
        .game_listeners(&jar, true)
        .listeners
        .into_iter()
        .filter(|l| l.event == GameEvent::RegisterCommands)
        .collect();
    assert_eq!(listeners.len(), 1);
    assert_eq!(listeners[0].source, "CommandRegistrationCallback.EVENT");
    // Nothing is in the tree before the server builds it.
    assert!(host.command_tree().nodes.is_empty());
    let mut firing = EventFiring::new(
        GameEvent::RegisterCommands,
        facade(),
        EventContext::default(),
    );
    jar.run_game_listener(&listeners[0], &mut firing, &mut host, &budget())
        .unwrap();

    let tree = host.command_tree();
    let roots: Vec<(&str, Option<&Requirement>)> = tree
        .roots()
        .map(|(_, node)| (node.kind.name(), node.requirement.as_ref()))
        .collect();
    assert_eq!(roots[0], ("greet", Some(&Requirement::Level(2))));
    assert_eq!(roots[1].0, "whoami");
    assert!(matches!(roots[1].1, Some(Requirement::Predicate(_))));
    assert_eq!(roots[2], ("boom", None));
    let (_, greet) = tree.roots().next().unwrap();
    assert!(greet.command.is_none());
    let count = &tree.nodes[greet.children[0]];
    assert_eq!(
        count.kind,
        NodeKind::Argument {
            name: "count".into(),
            kind: ArgumentKind::Integer { min: 1, max: 64 }
        }
    );
    assert!(count.command.is_none());
    let name = &tree.nodes[count.children[0]];
    assert_eq!(
        name.kind,
        NodeKind::Argument {
            name: "name".into(),
            kind: ArgumentKind::Word
        }
    );
    let greet_command = name.command.clone().expect("executes");

    // The lambda requirement is classified by running it: moderators.
    let (_, whoami) = tree.roots().nth(1).unwrap();
    let requirement = whoami.requirement.clone().unwrap();
    assert_eq!(
        jar.requirement_level(&requirement, true, &mut host, &budget())
            .unwrap(),
        1
    );
    assert!(
        !jar.check_requirement(
            &requirement,
            &source(0, Some(ANA)),
            facade(),
            &mut host,
            &budget()
        )
        .unwrap()
    );

    // `/greet 3 Bob`: the callback reads the parsed int and string, and its
    // `sendSuccess` supplier makes the feedback line.
    let run = jar.run_command(
        &greet_command,
        &CommandInvocation {
            input: "greet 3 Bob".into(),
            source: source(2, Some(ANA)),
            arguments: vec![
                ("count".into(), CommandArgument::Int(3)),
                ("name".into(), CommandArgument::Str("Bob".into())),
            ],
        },
        facade(),
        &mut host,
        &budget(),
    );
    assert_eq!(run.outcome, CommandOutcome::Returned(30));
    assert_eq!(
        run.messages,
        [CommandMessage {
            kind: MessageKind::Success { broadcast: true },
            text: CommandText {
                text: "Hello Bob x3".into(),
                translate: false,
                component: None,
            },
        }]
    );

    // `/whoami` from a player sees the player's name and the static the
    // previous command wrote; from the console it is vanilla's syntax error.
    let whoami_command = whoami.command.clone().unwrap();
    let as_player = jar.run_command(
        &whoami_command,
        &CommandInvocation {
            input: "whoami".into(),
            source: source(1, Some(ANA)),
            arguments: Vec::new(),
        },
        facade(),
        &mut host,
        &budget(),
    );
    assert_eq!(as_player.outcome, CommandOutcome::Returned(1));
    assert_eq!(as_player.messages[0].kind, MessageKind::System);
    // The plain text reads the key as is; the component keeps the colours,
    // the sibling order and the translation's arguments as vanilla's JSON.
    assert_eq!(
        as_player.messages[0].text.text,
        "You are Ana, greeted 3demo.times"
    );
    let component: serde_json::Value =
        serde_json::from_str(as_player.messages[0].text.component.as_deref().unwrap()).unwrap();
    assert_eq!(
        component,
        serde_json::json!({
            "text": "You are ",
            "extra": [
                {"text": "Ana", "color": "aqua"},
                {"text": ", greeted 3"},
                {"translate": "demo.times", "with": [3, "Ana"], "color": "gold"},
            ],
        })
    );
    let as_console = jar.run_command(
        &whoami_command,
        &CommandInvocation {
            input: "whoami".into(),
            source: source(4, None),
            arguments: Vec::new(),
        },
        facade(),
        &mut host,
        &budget(),
    );
    assert_eq!(
        as_console.outcome,
        CommandOutcome::Syntax(CommandText {
            text: "permissions.requires.player".into(),
            translate: true,
            component: None,
        })
    );

    // `/boom` reaches a member the façade does not model: refused, by name.
    let (_, boom) = tree.roots().nth(2).unwrap();
    let refused = jar.run_command(
        boom.command.as_ref().unwrap(),
        &CommandInvocation {
            input: "boom".into(),
            source: source(4, None),
            arguments: Vec::new(),
        },
        facade(),
        &mut host,
        &budget(),
    );
    match refused.outcome {
        CommandOutcome::Refused(reason) => assert!(reason.contains("registryAccess"), "{reason}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&root);
}

const BOB: u128 = 0x0fed_cba9_8765_4321_0fed_cba9_8765_4321;

/// `EntityArgument`'s getters over the selection the game resolved, with `EntitySelector`'s
/// checks (`findSingleEntity`, `findSinglePlayer`, `getEntities`/`getPlayers` on an empty list):
/// vanilla 26.3's `EntityArgument`/`EntitySelector`, its keys from `EntityArgument`'s exception
/// types. A player getter on an any-entity selector is refused (counted), never answered.
#[test]
fn entity_selectors_answer_their_getters_with_vanillas_checks() {
    use horizon_native_java::brigadier::SelectedEntity;
    let root = scratch("selectors");
    let Some(jar_path) = build_jar(&root) else {
        eprintln!("skipped: no javac");
        return;
    };
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = StdHost::new();
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    let listener = host
        .game_listeners(&jar, true)
        .listeners
        .into_iter()
        .find(|l| l.event == GameEvent::RegisterCommands)
        .unwrap();
    let mut firing = EventFiring::new(
        GameEvent::RegisterCommands,
        facade(),
        EventContext::default(),
    );
    jar.run_game_listener(&listener, &mut firing, &mut host, &budget())
        .unwrap();
    let tree = host.command_tree();
    let command = |literal: &str, kind: ArgumentKind| {
        let (_, root) = tree
            .roots()
            .find(|(_, node)| node.kind.name() == literal)
            .unwrap_or_else(|| panic!("/{literal} is registered"));
        let argument = &tree.nodes[root.children[0]];
        match &argument.kind {
            NodeKind::Argument { kind: found, .. } => assert_eq!(found, &kind, "/{literal}"),
            other => panic!("/{literal}: {other:?}"),
        }
        argument.command.clone().expect("executes")
    };
    let entities = ArgumentKind::Entity {
        single: false,
        players: false,
    };
    let players = ArgumentKind::Entity {
        single: false,
        players: true,
    };
    let sel = command("sel", entities.clone());
    let opt = command("opt", entities.clone());
    let selp = command("selp", entities);
    let one = command(
        "one",
        ArgumentKind::Entity {
            single: true,
            players: false,
        },
    );
    let who = command("who", players.clone());
    let me = command("me", players);
    let mut run = |command, name: &str, value: CommandArgument| {
        jar.run_command(
            command,
            &CommandInvocation {
                input: name.into(),
                source: source(2, Some(ANA)),
                arguments: vec![(name.into(), value)],
            },
            facade(),
            &mut host,
            &budget(),
        )
    };
    let syntax = |key: &str| {
        CommandOutcome::Syntax(CommandText {
            text: key.into(),
            translate: true,
            component: None,
        })
    };
    let picked = |entities: &[SelectedEntity]| CommandArgument::Entities(entities.to_vec());
    let (ana, cow, pig) = (
        SelectedEntity::Player(ANA),
        SelectedEntity::Entity(42),
        SelectedEntity::Entity(43),
    );

    // `getEntities`: the whole selection, players and mobs alike; none is `notfound.entity`.
    assert_eq!(
        run(&sel, "targets", picked(&[ana, cow, pig])).outcome,
        CommandOutcome::Returned(3)
    );
    assert_eq!(
        run(&sel, "targets", picked(&[])).outcome,
        syntax("argument.entity.notfound.entity")
    );
    // `getOptionalEntities` returns the empty list.
    assert_eq!(
        run(&opt, "targets", picked(&[])).outcome,
        CommandOutcome::Returned(0)
    );
    // `getEntity`: exactly one, else `notfound.entity` or `toomany`.
    assert_eq!(
        run(&one, "target", picked(&[cow])).outcome,
        CommandOutcome::Returned(1)
    );
    assert_eq!(
        run(&one, "target", picked(&[cow, pig])).outcome,
        syntax("argument.entity.toomany")
    );
    assert_eq!(
        run(&one, "target", picked(&[])).outcome,
        syntax("argument.entity.notfound.entity")
    );
    // `getPlayers` on a players selector: every selected player, in order.
    let both = run(&who, "targets", CommandArgument::Players(vec![BOB, ANA]));
    assert_eq!(both.outcome, CommandOutcome::Returned(2));
    assert_eq!(both.messages[0].text.text, "Bob;Ana;");
    let none = run(&who, "targets", CommandArgument::Players(Vec::new()));
    assert_eq!(none.outcome, syntax("argument.entity.notfound.player"));
    // `getPlayer` (`findSinglePlayer`): anything but one player is `notfound.player`.
    assert_eq!(
        run(&me, "target", CommandArgument::Players(vec![ANA])).outcome,
        CommandOutcome::Returned(1)
    );
    assert_eq!(
        run(&me, "target", CommandArgument::Players(vec![ANA, BOB])).outcome,
        syntax("argument.entity.notfound.player")
    );
    // A player getter on an any-entity selector: refused by name, not answered.
    match run(&selp, "targets", picked(&[ana])).outcome {
        CommandOutcome::Refused(reason) => assert!(reason.contains("getPlayers"), "{reason}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&root);
}

const CLIENT_MOD: &str = r#"
package demo;
import com.mojang.brigadier.builder.LiteralArgumentBuilder;
import net.fabricmc.fabric.api.client.command.v2.ClientCommandRegistrationCallback;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
public final class CmdMod {
  public void onInitializeClient() {
    ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {});
    ClientCommandRegistrationCallback.EVENT.register((d, c) -> {
      if (d.getRoot().getChild("alpha") != null) throw new IllegalStateException("old tree");
      d.register(LiteralArgumentBuilder.literal("alpha"));
    });
    ClientCommandRegistrationCallback.EVENT.register((d, c) -> {
      if (d.getRoot().getChild("alpha") == null) throw new IllegalStateException("missing alpha");
      d.register(LiteralArgumentBuilder.literal("beta"));
    });
  }
} // CmdMod
"#;

#[test]
fn client_json_collects_both_commands_on_one_login() {
    let root = scratch("client-json");
    let Some(path) = build_entry(&root, CLIENT_MOD, "client") else {
        eprintln!("skipped: no javac");
        return;
    };
    let output = Command::new(env!("CARGO_BIN_EXE_horizon-native-java"))
        .arg("--json")
        .arg(path)
        .arg("client")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{stdout} {:?}", output.stderr);
    let report: serde_json::Value =
        serde_json::from_str(stdout.lines().rev().find(|s| s.starts_with('{')).unwrap()).unwrap();
    let commands = &report["commands"];
    assert_eq!(commands["listeners"], 2, "{report}");
    assert_eq!(commands["refused"], serde_json::Value::Null, "{commands}");
    assert_eq!(commands["roots"], serde_json::json!(["alpha", "beta"]));
    assert_eq!(commands["nodes"], 3);
    assert_eq!(report["verdict"], "ran-clean");
    assert_eq!(report["unknown_host_call_count"], 0);
}

#[test]
fn each_host_sees_one_login_across_join_and_command_listeners() {
    let root = scratch("client-logins");
    let Some(path) = build_entry(&root, CLIENT_MOD, "client") else {
        eprintln!("skipped: no javac");
        return;
    };
    let jar = NativeJar::from_path(&path).unwrap();
    let mut host = StdHost::new().with_environment_type("CLIENT");
    jar.execute("demo/CmdMod", None, "client", &mut host)
        .unwrap();
    let listeners = host.game_listeners(&jar, false).listeners;
    let join_listener = listeners
        .iter()
        .find(|l| l.event == GameEvent::ClientJoin)
        .unwrap();
    let commands: Vec<_> = listeners
        .iter()
        .filter(|l| l.event == GameEvent::ClientRegisterCommands)
        .collect();
    assert_eq!(commands.len(), 2);
    let mut hosts = [host.clone(), host.clone(), host.clone(), host];
    let fire = |event| {
        EventFiring::new(
            event,
            Arc::new(EventFacade::default()),
            EventContext::default(),
        )
    };
    for login in 0..3 {
        let mut join = fire(GameEvent::ClientJoin);
        let mut registration = fire(GameEvent::ClientRegisterCommands);
        for (index, host) in hosts.iter_mut().enumerate() {
            // No listeners, JOIN alone, one command, and both commands. The JOIN-only
            // host enters through run_game_listener without a separate owner notification.
            if index != 1 {
                join.notify_client_join(host);
            }
            if index != 0 {
                jar.run_game_listener(join_listener, &mut join, host, &budget())
                    .unwrap();
            }
            assert_eq!(
                host.unknown_host_call_count(),
                login,
                "host {index} on login {login}"
            );
            assert!(
                host.client_command_tree().roots().next().is_none(),
                "old tree on host {index}"
            );
            let count = index.saturating_sub(1);
            for command in &commands[..count] {
                jar.run_game_listener(command, &mut registration, host, &budget())
                    .unwrap();
            }
            assert_eq!(host.client_command_tree().roots().count(), count);
            assert_eq!(
                host.unknown_host_call_count(),
                login,
                "callbacks counted on host {index}"
            );
            if login != 0 {
                assert_eq!(
                    host.unknown_host_calls(),
                    vec![(
                        format!("bridge: {}", horizon_native_java::SECOND_CLIENT_JOIN),
                        login
                    )]
                );
            }
        }
    }
}

#[test]
fn join_without_commands_counts_a_retained_player_on_reconnect() {
    use horizon_native_java::client_surface::{ClientPlayer, ClientSnapshot};
    let root = scratch("join-only");
    let source = r#"
package demo;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.minecraft.client.player.LocalPlayer;
public final class CmdMod {
  static LocalPlayer saved;
  public void onInitializeClient() {
    ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {
      if (saved == null) saved = client.player;
      else saved.getId();
    });
  }
} // CmdMod
"#;
    let Some(path) = build_entry(&root, source, "client") else {
        eprintln!("skipped: no javac");
        return;
    };
    let jar = NativeJar::from_path(&path).unwrap();
    let mut host = StdHost::new().with_environment_type("CLIENT");
    jar.execute("demo/CmdMod", None, "client", &mut host)
        .unwrap();
    let listeners = host.game_listeners(&jar, false).listeners;
    assert_eq!(listeners.len(), 1);
    assert_eq!(listeners[0].event, GameEvent::ClientJoin);
    for (login, entity_id) in [42, 57, 57].into_iter().enumerate() {
        let frame = ClientSnapshot {
            player: Some(ClientPlayer {
                entity_id,
                uuid: 7,
                ..Default::default()
            }),
            ..Default::default()
        };
        host.begin_client_frame(Arc::new(frame), &[]);
        let mut join = EventFiring::new(
            GameEvent::ClientJoin,
            Arc::new(EventFacade::default()),
            EventContext::default(),
        );
        jar.run_game_listener(&listeners[0], &mut join, &mut host, &budget())
            .unwrap();
        host.end_client_frame();
        assert_eq!(host.unknown_host_call_count(), login);
        host.begin_client_frame(Arc::new(ClientSnapshot::default()), &[]);
        host.end_client_frame();
    }
    assert_eq!(
        host.unknown_host_calls(),
        vec![(
            format!("bridge: {}", horizon_native_java::SECOND_CLIENT_JOIN),
            2
        )]
    );
}
