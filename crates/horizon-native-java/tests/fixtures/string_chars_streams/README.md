# String.chars / codePoints, Stream.iterator, Stream.toArray(IntFunction): oracle

Captured with Java 25 (`openjdk version "25.0.5.1" 2026-11-17`), no library jar.

```sh
J=/usr/lib/jvm/java-25-openjdk/bin
mkdir classes
$J/javac --release 21 -d classes demo/Probe.java
$J/java -cp classes demo.Probe > java25.txt
```

`Probe.main` prints every row of `rows()`: `<name>=<result>`, with ` | <log>` appended when the
row's lambdas logged (each `peek`/`map`/`filter` lambda and each `hasNext`/`next` of an iterator
drain logs, so the line shows the order the JDK runs them in). A row that throws prints
`<exception class>:<message>`. `one(int)` runs a single row, which the test uses to report the
rows that differ one by one.

Groups of rows (the prefix of each name):

- `chars-*`, `codepoints-*`, `charsequence-*`: `String.chars()` / `codePoints()` (a surrogate pair
  is two units for `chars()`, one code point for `codePoints()`) with the `IntStream` operations a
  mod calls on them: `count`, `sum`, `filter`, `map`, `mapToObj`, `mapToLong`, `boxed`, `flatMap`,
  `allMatch`/`anyMatch`/`noneMatch`, `forEach`, `peek`, `skip`/`limit`, `distinct`/`sorted`,
  `reduce`, `collect(Supplier, ObjIntConsumer, BiConsumer)`, `max`/`min`/`average` (also on
  `asLongStream()`), `findFirst`, `toArray`. `count()` of a `SIZED` stream runs no `peek`
  (`chars()` is always `SIZED`; `codePoints()` only for a Latin-1 string).
- `iter-*`: `Stream.iterator()` over `List.of`, `Stream.of`, `IntStream`/`chars` boxed, an
  `ArrayList` (late binding, a `set` between two pulls, a structural change made by a lambda) and
  a `HashSet`, through `map`, `filter`, `peek`, `sorted`, `limit`, `skip`, `distinct` and
  `flatMap`. The logs show the iterator pulls one source element per `hasNext`/`next` (a lambda
  runs when the iterator first needs the element it makes), `hasNext` is idempotent, `next` at the
  end throws `NoSuchElementException` (no message), `remove` throws
  `UnsupportedOperationException: remove`, a used stream throws `IllegalStateException`.
  `forEachRemaining` is only answered on an iterator with stages that has already pulled
  (`hasNext`/`next` called): the JDK then finishes with the same pull loop (rows `iter-peek-*-fer*`,
  `iter-flatMap-next-fer`, `iter-sorted-hasNext-fer`, `iter-limit-hasNext-fer`); a `null` action throws
  `NullPointerException` first. A `sorted` comparator (or `Comparable` cast) that throws in the
  first `hasNext` is `iter-sorted-*-first`.
- `iter-*-throws-then-continues`: a stage that throws before the push buffered anything (a `peek` on
  the first element a `flatMap` made, a `map`, a `filter`, a `flatMap` lambda): the next pull goes on
  with the next source element. One that throws after the push buffered elements is not answered
  (`countedIteratorStalePartialBuffer*`): the JDK's next pull drops the partial buffer, or skips its
  first slot when the throw came on the first pull. `iter-fer-action-uses-other-iterator`: a
  `forEachRemaining` action may use another iterator; one that calls `hasNext`/`next`/`forEachRemaining`
  on the iterator it runs for is counted (`countedForEachRemainingAction*`), as the element such a call
  pulls never reaches the action.
- `array-*`: `Stream.toArray(IntFunction)`. A sized pipeline (`SIZED` source through `map`,
  `peek`, `sorted`, `skip`, `limit`) calls the generator first, with the exact size, and a wrong
  size throws `IllegalStateException: Begin size N is not equal to fixed size M`, a wrong element
  type `ArrayStoreException: <element class>`; any other pipeline (`filter`, `distinct`, `flatMap`)
  runs first and calls the generator with the count: a too-short array throws
  `IndexOutOfBoundsException: does not fit`, a longer one keeps `null`s after the elements, a
  wrong element type throws `System.arraycopy`'s `ArrayStoreException` after copying the
  elements before it, a `null` result throws `NullPointerException: Cannot read the array length
  because "array" is null` (the sized path says `"this.array"`), a `null` generator one naming
  `generator` (sized) or `arrayFactory` (unsized). A pipeline with a `sorted` stage calls the
  generator first, then runs the upstream lambdas, then `sorted` checks the array when it ends
  (`array-sorted-peek-sized`, `array-sorted-peek-after-sized`, `array-sorted-wrong-type`); a
  wrong-sized or `null` array there throws only after the upstream lambdas ran, which the model does
  not reproduce, so it is counted.
  `array-raw-*`: a raw `IntFunction` returning an array of arrays is an `Object[]` for the erased cast
  (the stores decide: `ArrayStoreException: java.lang.Integer` sized, `arraycopy`'s message unsized);
  one returning a primitive array or a non-array (`int[]::new`, `n -> "s"`, sized or not, even an
  empty `int[]`) throws a `ClassCastException` the runtime does not word, so it is counted
  (`countedToArrayRaw*`).
- `chars-*double-sum`: `DoubleStream.sum()` over integer-valued doubles (`-0.0` elements sum to
  `0.0`). The JDK adds with Kahan compensation, so any sum that is not made of integers the
  doubles hold exactly (ten `0.1`s are `1.0`) is counted.

`rows()` is the whole oracle (`java25.txt`). The `counted*` methods are not in it: they are the
shapes the runtime does not answer (`Stream.concat(...).iterator()`, `IntStream.iterator()`, a
parallel pipeline's iterator, `summaryStatistics()`, `DoubleStream.max()`, `StringBuilder.chars()`,
a list that changed between two pulls, `forEachRemaining` of an iterator that has not pulled yet or
has no stage or whose action changes the list or calls the iterator, a `hasNext` after a `sorted` threw
or after a stage (or the list's `modCount` check) threw with elements already buffered,
`Arrays.stream(array, from, to)` outside the array or on a primitive array, `Stream.of((T[]) null)`,
`toArray(generator)` with a `sorted` stage and a wrong-sized or `null` array, `toArray(generator)`
with a raw generator that returns a primitive array or a non-array, and a compensated
`DoubleStream.sum()`); the test checks each stays counted. A handle left in a static field by one run
is not an iterator of the next (`keepIterator`/`useKeptIterator`: the test runs both on one host).

Review round 2 (`slice-*`, `of-*`, `*-rangeClosed-*`, `collect-*-accumulator`, `iter-cme-after-push-filter-out`):
`Arrays.stream(array, from, to)` takes the slice, `Stream.of((Object) array)` keeps the array as one
element (only `of(T...)` unpacks), `rangeClosed(MAX, MAX)` holds `MAX`, and a primitive stream's
`collect(supplier, accumulator, combiner)` calls the accumulator as `ObjIntConsumer`/`ObjLongConsumer`/
`ObjDoubleConsumer` (class `Acc` has all four `accept` overloads, the row shows which one ran).

Review round 3 (`late-array-*`, `late-unmodifiable-*`, `late-synchronized-*`, `unmodifiable-*`, `late-aslist-*`,
`aslist-*`, `vector-*`, `stack-*`, `arraylist-*`): a source the JDK reads when the pipeline runs, not when
the stream is made. `Arrays.stream(array[, from, to])` and `Stream.of(T...)` keep the array: a write
before the terminal, between two pulls of an iterator or by a lambda ahead of the traversal is seen (an
`ArraySpliterator` reads `a[i]` as it goes), so `toArray(generator)`, `toList()`, `forEach`, `limit`,
`sorted`, `Stream.concat` and an iterator with a stage read the array as it is then. A
`Collections.unmodifiableX`/`synchronizedX` view's `stream()` is its backing collection's (late binding,
fail-fast on the backing `modCount`). An `Arrays.asList` view and its `subList` window bind late and have
no `modCount`: what they hold when the traversal starts is read, and a change under a traversal is
counted (`countedAsList*`). `Vector`/`Stack` `remove(Object)` bumps `modCount` for an absent element
(`ArrayList`'s does not; `removeAll`, `retainAll` and `removeIf` that change nothing do not bump either),
so a lambda that does it makes the next check throw (`vector-*`, `stack-*`); the partial-push and
between-pulls iterator shapes stay counted (`countedUnmodifiableIterPeekAdd`, `countedVector*`,
`countedStack*`, `countedAsList*`). A stage-less `Arrays.stream(array).iterator()` is still the host
list iterator over a copy (it runs no lambda, nothing counts it).
