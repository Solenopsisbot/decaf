package decaf.rt.fabric;

import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.stream.Collectors;

/**
 * Verifies that {@link FabricClassLoader#parentFirst}, {@link FabricClassLoader#parentFirstResource},
 * and {@link FabricClassLoader#parentFirstInternal} match the exact original 20-prefix + boot-layer
 * {@code PLATFORM_PACKAGES} predicate across every boot package, every allow-listed prefix,
 * boundary near-misses, and crafted embedded-dot resource paths.
 */
public final class ParentFirstProbe {
    private static final Set<String> REF_PLATFORM_PACKAGES = ModuleLayer.boot().modules().stream()
            .flatMap(module -> module.getPackages().stream()).collect(Collectors.toUnmodifiableSet());

    private static boolean referenceParentFirst(String name) {
        int dot = name.lastIndexOf('.');
        return (dot >= 0 && REF_PLATFORM_PACKAGES.contains(name.substring(0, dot)))
                || name.startsWith("java.") || name.startsWith("decaf.")
                || name.startsWith("net.minecraft.") || name.startsWith("com.mojang.")
                || name.startsWith("net.fabricmc.api.") || name.startsWith("net.fabricmc.loader.")
                || name.startsWith("net.fabricmc.fabric.")
                || name.startsWith("com.google.gson.") || name.startsWith("com.google.common.")
                || name.startsWith("com.google.thirdparty.") || name.startsWith("com.google.errorprone.")
                || name.startsWith("org.slf4j.")
                || name.startsWith("it.unimi.dsi.fastutil.") || name.startsWith("io.netty.")
                || name.startsWith("org.apache.") || name.startsWith("org.joml.")
                || name.startsWith("org.lwjgl.") || name.startsWith("org.objectweb.asm.")
                || name.startsWith("org.spongepowered.") || name.startsWith("com.llamalad7.mixinextras.");
    }

    public static void main(String[] args) {
        List<String> binaryNames = new ArrayList<>();
        // Every boot-layer package and near-miss siblings.
        for (String pkg : REF_PLATFORM_PACKAGES) {
            binaryNames.add(pkg + ".Cls");
            binaryNames.add(pkg + ".sub.Cls");
            binaryNames.add(pkg + "x.Cls");
            binaryNames.add(pkg);
        }
        // Every explicit prefix, nested names, and near-misses.
        String[] prefixes = {
                "java.", "decaf.", "net.minecraft.", "com.mojang.",
                "net.fabricmc.api.", "net.fabricmc.loader.", "net.fabricmc.fabric.",
                "com.google.gson.", "com.google.common.", "com.google.thirdparty.", "com.google.errorprone.",
                "org.slf4j.", "it.unimi.dsi.fastutil.", "io.netty.", "org.apache.", "org.joml.",
                "org.lwjgl.", "org.objectweb.asm.", "org.spongepowered.", "com.llamalad7.mixinextras."
        };
        for (String p : prefixes) {
            String bare = p.substring(0, p.length() - 1);
            binaryNames.add(p);
            binaryNames.add(p + "Foo");
            binaryNames.add(p + "sub.Bar");
            binaryNames.add(bare);
            binaryNames.add(bare + "x.Foo");
            binaryNames.add(bare + "2.Foo");
        }
        // Common mod packages and edge cases.
        binaryNames.addAll(List.of(
                "", "Foo", ".Foo", "..Foo", "a", "a.B",
                "com.Foo", "org.Foo", "net.Foo", "io.Foo", "it.Foo", "java.Foo", "decaf.Foo",
                "com.natamus.collective.Collective", "com.sun.Fake", "com.sun2.Fake", "com.sun.net.httpserver.HttpServer",
                "org.w3c.dom.Node", "org.w3c.dom2.Node", "org.w3cx.Node",
                "org.xml.sax.Attributes", "org.ietf.jgss.Oid", "org.example.Mod",
                "net.fabricmc.Mod", "net.fabricmc.yarn.Test", "net.blay09.mods.balm.Balm",
                "me.shedaniel.clothconfig.Config", "de.keksuccino.fancymenu.FancyMenu",
                "fuzs.puzzleslib.PuzzlesLib", "dev.architectury.Hooks", "xaero.minimap.Map",
                "javax.crypto.Cipher", "javax.fake.NotPlatform", "jdk.internal.misc.Unsafe",
                "jdk.fake.NotPlatform", "sun.misc.Unsafe", "sun.fake.NotPlatform",
                "com.google.inject.Injector", "com.llamalad7.other.Foo",
                "it.unimi.dsi.other.Foo", "io.other.Foo", "é.Foo", "é.bar.Baz"
        ));

        int checked = 0;
        for (String name : binaryNames) {
            boolean want = referenceParentFirst(name);
            boolean got = FabricClassLoader.parentFirst(name);
            if (got != want) {
                throw new AssertionError("parentFirst(" + name + "): got=" + got + " want=" + want);
            }
            String internal = name.replace('.', '/');
            boolean wantInternal = referenceParentFirst(internal.replace('/', '.'));
            boolean gotInternal = FabricClassLoader.parentFirstInternal(internal);
            if (gotInternal != wantInternal) {
                throw new AssertionError("parentFirstInternal(" + internal + "): got=" + gotInternal
                        + " want=" + wantInternal);
            }
            String resource = internal + ".class";
            boolean gotRes = FabricClassLoader.parentFirstResource(resource);
            if (gotRes != wantInternal) {
                throw new AssertionError("parentFirstResource(" + resource + "): got=" + gotRes
                        + " want=" + wantInternal);
            }
            checked += 3;
        }
        // Crafted embedded-dot internal names / resource paths where '/' -> '.' creates a matching prefix.
        for (String internal : List.of(
                "java.lang/Foo", "net.minecraft/Block", "com/google.gson/Gson",
                "com.sun/net/httpserver/HttpServer", "org/w3c.dom/Node", "me/foo.bar/Mod",
                ".class", "java./Foo", "com/mojang.authlib/GameProfile")) {
            boolean want = referenceParentFirst(internal.replace('/', '.'));
            if (FabricClassLoader.parentFirstInternal(internal) != want) {
                throw new AssertionError("parentFirstInternal crafted(" + internal + ") mismatch");
            }
            if (FabricClassLoader.parentFirstResource(internal + ".class") != want) {
                throw new AssertionError("parentFirstResource crafted(" + internal + ".class) mismatch");
            }
            checked += 2;
        }
        System.out.println("parent-first probe: " + checked + " checks, identical");
    }
}
