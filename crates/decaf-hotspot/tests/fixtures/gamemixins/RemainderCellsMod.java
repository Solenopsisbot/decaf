package fx;

import fixture.RemainderCells;
import net.minecraft.core.component.DataComponentPatch;
import net.minecraft.world.item.ItemStackTemplate;
import net.minecraft.world.item.Items;

/** Entrypoints around the shipped {@code BCLib.onInitialize}. */
public final class RemainderCellsMod {
    private RemainderCellsMod() {}

    private static void check(boolean condition, String what) {
        if (!condition) throw new AssertionError(what);
    }

    /** After BCLib: its own template is there, and no other item has one. */
    public static void shipped() {
        Object[] first = RemainderCells.read(Items.POTION);
        check(first != null && first[0] instanceof ItemStackTemplate, "BCLib's template");
        var template = (ItemStackTemplate) first[0];
        check(template.item() == Items.GLASS_BOTTLE.builtInRegistryHolder(), "the glass bottle");
        check(template.count() == 1, "one");
        check(template.components() == DataComponentPatch.EMPTY, "no components");
        check(RemainderCells.read(Items.POTION)[0] == template, "the same object");

        // The bridge models the potion alone.
        for (var other : new Object[]{Items.GLASS_BOTTLE, Items.WATER_BUCKET, Items.SPLASH_POTION}) {
            check(RemainderCells.read(other) == null, "another item was read");
            check(!RemainderCells.write(other, template), "another item was written");
            check(RemainderCells.read(other) == null, "a refused write made it known");
        }
        check(RemainderCells.read(Items.POTION)[0] == template, "another item changed the potion");
    }

    /** Before BCLib: known to be empty, then a template which BCLib's getter must see. */
    public static void seeded() {
        Object[] empty = RemainderCells.read(Items.POTION);
        check(empty != null && empty[0] == null, "a known empty remainder");
        var template = new ItemStackTemplate(Items.GLASS_BOTTLE);
        check(RemainderCells.write(Items.POTION, template), "the glass bottle was refused");
        check(RemainderCells.read(Items.POTION)[0] == template, "the same object");
    }

    /** Before BCLib: operands the setter must refuse, and must not hand out afterwards. */
    public static void refusedTemplate() {
        var stone = new ItemStackTemplate(Items.STONE);
        check(!RemainderCells.write(Items.POTION, stone), "a stone template was written");
        Object[] now = RemainderCells.read(Items.POTION);
        check(now == null, "a refused template was read");
    }

    public static void refusedObject() {
        check(!RemainderCells.write(Items.POTION, Items.GLASS_BOTTLE), "an item was written as a template");
        Object[] now = RemainderCells.read(Items.POTION);
        check(now == null, "a refused object was read");
    }

    /** With another writer of the field selected, nothing about it is known. */
    public static void unknown() {
        check(RemainderCells.read(Items.POTION) == null, "read under an unreviewed Mixin");
        check(!RemainderCells.write(Items.POTION, new ItemStackTemplate(Items.GLASS_BOTTLE)), "written under an unreviewed Mixin");
    }

    /** The launch alone is the test. */
    public static void nothing() {}
}
