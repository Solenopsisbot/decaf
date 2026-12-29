# Initial `Item.craftingRemainingItem` of every vanilla 26.3 item

`src/vanilla_item_remainders_26_3.tsv` is the output of `derive.py`, which only reads class files
(`classfile.py`); no game code runs. From `crates/horizon-native-java`:

```sh
python3 -IB tests/fixtures/vanilla_item_remainders/derive.py "$MC263_CLIENT_JAR" \
  src/vanilla_item_ids_java25.txt > src/vanilla_item_remainders_26_3.tsv
```

| File | SHA-256 |
| --- | --- |
| 26.3 client jar (required for the registry) | `4508d006323f24fa02876310c192d739af56516eb259000ac50f0909a68c9a2d` |
| Extracted 26.3 server jar | `a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6` |
| `vanilla_item_remainders_26_3.tsv` (output) | `54f7aa81dc2b9ad342c301f458febc595ba6da767303ca4fa4e73d0245cd19ff` |

For the server check, append the extracted server jar path to the command. Both sides must
give the same table. The server lacks client models, so the script still checks the captured
id list against the pinned client assets, then examines the server classes independently.

## Why the other 1,653 rows are `null`

The script checks each step and prints no table if one fails.

1. In the whole jar, only `Item` and `Item$Properties` contain the name `craftingRemainingItem`, and
   only `Item$Properties` and `Items` contain `craftRemainder`.
2. `Item.craftingRemainingItem` is private final. Its one write, in `Item.<init>(Properties)`, copies
   the `Properties` field.
3. That field is private and starts null. Its one write is in `craftRemainder(ItemStackTemplate)`,
   which `craftRemainder(Item)` calls. `Item$Properties` has no subclass.
4. `Items` calls `craftRemainder` only in `<clinit>`, which has no branch, and holds no method handle
   to it.
5. There are five calls, each on a new `Properties` used by one registration. Every other item is
   therefore built from a `Properties` whose field is null.

| `Items.<clinit>` offset | Item | Remainder |
| --- | --- | --- |
| 15588 | `minecraft:water_bucket` | `minecraft:bucket` |
| 15619 | `minecraft:lava_bucket` | `minecraft:bucket` |
| 15714 | `minecraft:milk_bucket` | `minecraft:bucket` |
| 20223 | `minecraft:dragon_breath` | `minecraft:glass_bottle` |
| 22839 | `minecraft:honey_bottle` | `minecraft:glass_bottle` |

`POTION` (17417 to 17463) calls `usingConvertsTo(GLASS_BOTTLE)`, which sets a component and not this
field. `GLASS_BOTTLE` (17403 to 17414) is registered with default properties. Both are `null`.

The ids are the Java 25 registry capture. The script checks that they match the names of the jar's
1,658 item definitions one for one.

## Limits

- The proof covers the vanilla classes as shipped. A Mixin, an access widener with a direct write,
  reflection or `Unsafe` in a mod can still change the field, so the caller has to guard for those.
- Both jars above were checked and gave the same table. The extracted server jar is of a local
  development cache, not a file Mojang ships by that hash.
