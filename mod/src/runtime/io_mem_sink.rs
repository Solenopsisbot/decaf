//! What a chain of writers has put into its sink at a given moment.
//!
//! The runtime keeps the text a writer chain was given, per sink, and encodes it with the sink's
//! charset when a file is committed or a `ByteArrayOutputStream` is read. That is Java's answer
//! only while the chain is *settled*: Java's `OutputStreamWriter` holds encoded bytes back until
//! `flush`/`close` (from 512 bytes on, small writes reach the sink), a `BufferedWriter` holds up to 8192 chars, each `OutputStreamWriter` writes its
//! own UTF-16 byte-order mark, and a raw `write(int)` to the byte stream goes around the writers
//! altogether. This module tracks the chain so that a read of a `ByteArrayOutputStream` is
//! answered only when the text is exactly what the stream holds (`jdk-25.0.5` oracle:
//! `tests/fixtures/utf16_writer_bom`), and counted otherwise.

use std::collections::{BTreeMap, BTreeSet};

/// Most UTF-16 units a writer may hold unflushed before Java could have spilled some of them to
/// the sink. On JDK 25 a run of small writes reaches the file once the encoder holds more than 512
/// bytes (one large write grows the buffer instead, so this bound is the cautious one). A unit
/// encodes to at most 3 bytes in the charsets the model encodes (a pair is 4 bytes for two units),
/// plus a 2-byte UTF-16 byte-order mark, so 170 units stay within 512 bytes.
pub(crate) const SPILL_UNITS: usize = 170;

/// Bookkeeping for the writers over modelled byte sinks.
#[derive(Default)]
pub(crate) struct IoMem {
    /// A writer marker to the marker of the writer or stream it wraps.
    wraps: BTreeMap<String, String>,
    /// Writers holding text written since their last flush: marker to sink key and unit count.
    dirty: BTreeMap<String, (String, usize)>,
    /// How many writer chains were opened over each byte sink.
    chains: BTreeMap<String, u32>,
    /// `PrintWriter`s built with `autoFlush`.
    autoflush: BTreeSet<String>,
    /// File sinks a writer has held more than [`SPILL_UNITS`] back from: Java may have written
    /// part of it to the file already, which a reader of the file would see.
    spilled: BTreeSet<String>,
    /// File sinks opened for appending: the bytes the file held when the writer opened (the new
    /// encoder starts after them, with its own byte-order mark) and how much of the sink's text
    /// they stand for.
    prefix: BTreeMap<String, (Vec<u8>, usize)>,
    /// File sinks a `PrintStream` publishes print by print: how much of the sink's text the file
    /// already holds, so a print encodes only what it added.
    published: BTreeMap<String, (usize, usize)>,
    /// File streams (`FileOutputStream`, `Files.newOutputStream`) a writer chain was built over.
    /// Each chain keeps its own encoder, buffer and byte-order mark, and raw bytes written to the
    /// stream go around it, so the order and count of the bytes the file holds is not the sink's
    /// text: a second chain, or raw bytes before or after one, are counted.
    chained: BTreeSet<String>,
    /// The writers and streams opened over a file in this run.
    opened: BTreeSet<String>,
    /// File input streams a reader or another stream was built over. Java's reader pulls a whole
    /// decoder buffer from the stream, so a raw read of the stream afterwards sees what is left
    /// after that buffer, not the next byte: the runtime hands out the next byte.
    wrapped_inputs: BTreeSet<String>,
    /// The path and the bytes a reader or input stream saw when it was opened. Java reads the
    /// file as it is at each read; the runtime reads its snapshot, so a read after the file
    /// changed is counted.
    snapshots: BTreeMap<String, (String, Vec<u8>)>,
    /// Writers and streams of a program's own class: marker to the JDK class it extends.
    extends: BTreeMap<String, String>,
}

impl IoMem {
    /// `marker` is an object of a program class that extends the JDK class `class`.
    pub(crate) fn extends(&mut self, marker: &str, class: &str) {
        self.extends.insert(marker.to_owned(), class.to_owned());
    }

    /// The JDK class `marker` is an object of: its own, or the one a program subclass extends
    /// (which is what buffers, encodes and holds its file open).
    pub(crate) fn class_of<'a>(&'a self, marker: &'a str) -> &'a str {
        self.extends.get(marker).map_or_else(
            || crate::runtime::jar_object::key_class(marker).unwrap_or_default(),
            String::as_str,
        )
    }

    pub(crate) fn wrap(&mut self, marker: &str, wrapped: &str) {
        self.wraps.insert(marker.to_owned(), wrapped.to_owned());
    }

    /// A chain that encodes into the byte sink `sink` was opened; the number of chains it has now.
    pub(crate) fn open_chain(&mut self, sink: &str) -> u32 {
        let count = self.chains.entry(sink.to_owned()).or_default();
        *count += 1;
        *count
    }

    /// The writer or stream `marker` was opened over a file.
    pub(crate) fn opened(&mut self, marker: &str) {
        self.opened.insert(marker.to_owned());
    }

    /// Whether the writer or stream `marker` was opened over a file in this run.
    pub(crate) fn is_opened(&self, marker: &str) -> bool {
        self.opened.contains(marker)
    }

    /// A chain was built over the file stream `stream`.
    pub(crate) fn chain_over_stream(&mut self, stream: &str) {
        self.chained.insert(stream.to_owned());
    }

    /// Whether a chain was ever built over the file stream `stream`.
    pub(crate) fn stream_has_chain(&self, stream: &str) -> bool {
        self.chained.contains(stream)
    }

    /// A reader or stream was built over the file input stream `stream`.
    pub(crate) fn wrap_input(&mut self, stream: &str) {
        self.wrapped_inputs.insert(stream.to_owned());
    }

    /// Whether a reader or stream was built over the file input stream `stream`.
    pub(crate) fn input_is_wrapped(&self, stream: &str) -> bool {
        self.wrapped_inputs.contains(stream)
    }

    /// The reader or input stream `marker` read the file `path` as `bytes` when it opened.
    pub(crate) fn snapshot(&mut self, marker: &str, path: &str, bytes: Vec<u8>) {
        self.snapshots
            .insert(marker.to_owned(), (path.to_owned(), bytes));
    }

    /// What `marker` saw of its file when it opened: the path and the bytes.
    pub(crate) fn snapshot_of(&self, marker: &str) -> Option<&(String, Vec<u8>)> {
        self.snapshots.get(marker)
    }

    /// `to` reads what `from` read: a reader built over another one.
    pub(crate) fn inherit_snapshot(&mut self, from: &str, to: &str) {
        if let Some(seen) = self.snapshots.get(from).cloned() {
            self.snapshots.insert(to.to_owned(), seen);
        }
    }

    pub(crate) fn set_autoflush(&mut self, marker: &str) {
        self.autoflush.insert(marker.to_owned());
    }

    pub(crate) fn autoflush(&self, marker: &str) -> bool {
        self.autoflush.contains(marker)
    }

    /// A writer opened `sink` for appending to a file that held `bytes` (the text of which is the
    /// first `text_len` bytes of the sink's text): its own encoder starts after them.
    pub(crate) fn begin_generation(&mut self, sink: &str, bytes: Vec<u8>, text_len: usize) {
        self.prefix.insert(sink.to_owned(), (bytes, text_len));
        self.published.remove(sink);
    }

    /// A writer truncated `sink`: nothing precedes its text.
    pub(crate) fn truncated(&mut self, sink: &str) {
        self.prefix.remove(sink);
        self.published.remove(sink);
    }

    /// The bytes before the current writer's text on `sink` and the length of the text they
    /// stand for.
    pub(crate) fn prefix(&self, sink: &str) -> (&[u8], usize) {
        self.prefix
            .get(sink)
            .map_or((&[], 0), |(bytes, len)| (bytes.as_slice(), *len))
    }

    /// How much of `sink`'s text and how many bytes a `PrintStream` last published, if it tracks
    /// them.
    pub(crate) fn published(&self, sink: &str) -> Option<(usize, usize)> {
        self.published.get(sink).copied()
    }

    pub(crate) fn set_published(&mut self, sink: &str, text_len: usize, bytes_len: usize) {
        self.published
            .insert(sink.to_owned(), (text_len, bytes_len));
    }

    /// The writer of `marker`'s chain that keeps what is written into it until a flush: a
    /// `BufferedWriter` over any sink, and, over a byte or file sink (`encodes`), an
    /// `OutputStreamWriter`, a `FileWriter` and a `PrintWriter` built over a stream or a file. A
    /// `PrintWriter` over a `Writer` passes text on, and a `PrintStream` flushes every print.
    pub(crate) fn holder(&self, marker: &str, encodes: bool) -> Option<String> {
        let chain = std::iter::once(marker.to_owned())
            .chain(self.wrapped_chain(marker))
            .collect::<Vec<_>>();
        chain.iter().enumerate().find_map(|(index, link)| {
            let class = self.class_of(link);
            let passes_on = class == "java/io/PrintWriter"
                && chain
                    .get(index + 1)
                    .is_some_and(|below| is_writer(self.class_of(below)));
            (class == "java/io/BufferedWriter" || (encodes && buffers_chars(class) && !passes_on))
                .then(|| link.clone())
        })
    }

    /// Whether text that stops in `holder` (`None`: it goes into the sink) gets to `sink` ahead
    /// of text written before it: some other writer of the sink, not one below `holder`, still
    /// holds text.
    pub(crate) fn overtakes(&self, sink: &str, holder: Option<&str>) -> bool {
        let below = holder.map_or_else(Vec::new, |holder| self.wrapped_chain(holder));
        self.dirty.iter().any(|(other, (key, _))| {
            key == sink && Some(other.as_str()) != holder && !below.contains(other)
        })
    }

    /// Whether a writer above `marker` holds text back.
    pub(crate) fn held_above(&self, marker: &str) -> bool {
        self.dirty
            .keys()
            .any(|outer| outer != marker && self.reaches(outer, marker))
    }

    /// The writers and streams `marker` wraps, nearest first.
    pub(crate) fn wrapped_chain(&self, marker: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut current = marker;
        while let Some(next) = self.wraps.get(current) {
            if chain.len() >= 64 {
                break;
            }
            chain.push(next.clone());
            current = next;
        }
        chain
    }

    fn reaches(&self, from: &str, to: &str) -> bool {
        let mut current = from;
        for _ in 0..64 {
            match self.wraps.get(current) {
                Some(next) if next == to => return true,
                Some(next) => current = next,
                None => return false,
            }
        }
        false
    }

    /// `units` UTF-16 units went into the buffering writer `marker`; whether it now holds more
    /// than [`SPILL_UNITS`].
    pub(crate) fn wrote(&mut self, marker: &str, sink: &str, units: usize) -> bool {
        let entry = self
            .dirty
            .entry(marker.to_owned())
            .or_insert_with(|| (sink.to_owned(), 0));
        entry.1 = entry.1.saturating_add(units);
        entry.1 > SPILL_UNITS
    }

    /// The file sink `sink` may hold part of the text a writer is holding back.
    pub(crate) fn spill(&mut self, sink: &str) {
        self.spilled.insert(sink.to_owned());
    }

    /// Whether a reader of the file sink `sink` may see part of a writer's held-back text.
    pub(crate) fn is_spilled(&self, sink: &str) -> bool {
        self.spilled.contains(sink)
    }

    /// `marker` was flushed or closed: it and every writer below it hold nothing back. A writer
    /// above it still may, and stays pending.
    pub(crate) fn flushed(&mut self, marker: &str) {
        let mut current = marker.to_owned();
        let mut guard = 0;
        loop {
            self.dirty.remove(&current);
            guard += 1;
            match self.wraps.get(&current) {
                Some(next) if guard < 64 => current = next.clone(),
                _ => break,
            }
        }
        let dirty = &self.dirty;
        self.spilled
            .retain(|sink| dirty.values().any(|(key, _)| key == sink));
    }

    /// Whether some writer over `sink` still holds text back.
    pub(crate) fn pending(&self, sink: &str) -> bool {
        self.dirty.values().any(|(key, _)| key == sink)
    }
}

/// Whether `sink` is a `ByteArrayOutputStream`'s own text sink.
pub(crate) fn is_byte_sink(sink: &str) -> bool {
    sink.starts_with("mem:") && sink.contains("java/io/ByteArrayOutputStream#")
}

/// Whether a writer or stream of class `class` encodes into the file stream `wrapped` it was built
/// over (an `OutputStreamWriter`, `PrintWriter` or `PrintStream` over a `FileOutputStream`, which is
/// also what `Files.newOutputStream` returns).
pub(crate) fn chains_over_file_stream(class: &str, wrapped: &str) -> bool {
    matches!(
        class,
        "java/io/OutputStreamWriter" | "java/io/PrintStream" | "java/io/PrintWriter"
    ) && crate::runtime::jar_object::key_class(wrapped) == Some("java/io/FileOutputStream")
}

/// Whether `class` is a writer that holds text back until it is flushed.
pub(crate) fn buffers_chars(class: &str) -> bool {
    matches!(
        class,
        "java/io/OutputStreamWriter"
            | "java/io/BufferedWriter"
            | "java/io/FileWriter"
            | "java/io/PrintWriter"
            | "java/io/Writer"
    )
}

/// Whether `class` is a `Writer`, which a writer over it hands characters to.
fn is_writer(class: &str) -> bool {
    class == "java/io/StringWriter" || buffers_chars(class)
}

/// Whether `class` is a writer or stream that keeps its own position in a file it writes.
pub(crate) fn is_file_writer(class: &str) -> bool {
    matches!(
        class,
        "java/io/OutputStreamWriter"
            | "java/io/BufferedWriter"
            | "java/io/FileWriter"
            | "java/io/PrintWriter"
            | "java/io/PrintStream"
            | "java/io/FileOutputStream"
            | "java/io/Writer"
    )
}

/// Whether `class` is a stream of bytes a writer chain encodes into.
pub(crate) fn is_byte_stream(class: &str) -> bool {
    matches!(
        class,
        "java/io/ByteArrayOutputStream"
            | "java/io/OutputStream"
            | "java/io/FileOutputStream"
            | "java/io/PrintStream"
    )
}

/// Whether `class` is a writer or stream the runtime models as a link of a writer chain.
pub(crate) fn is_chain_link(class: &str) -> bool {
    matches!(
        class,
        "java/io/BufferedWriter"
            | "java/io/FileWriter"
            | "java/io/OutputStreamWriter"
            | "java/io/StringWriter"
            | "java/io/PrintWriter"
            | "java/io/PrintStream"
            | "java/io/OutputStream"
            | "java/io/FileOutputStream"
            | "java/io/ByteArrayOutputStream"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_over_a_file_stream_is_remembered() {
        let mut mem = IoMem::default();
        assert!(!mem.stream_has_chain("stream"));
        mem.chain_over_stream("stream");
        assert!(mem.stream_has_chain("stream"));
        assert!(!mem.stream_has_chain("other"));
    }

    #[test]
    fn flush_clears_the_writer_and_the_ones_it_wraps_only() {
        let mut mem = IoMem::default();
        mem.wrap("outer", "inner");
        mem.wrote("outer", "mem:a", 3);
        mem.wrote("inner", "mem:a", 1);
        mem.flushed("inner");
        assert!(mem.pending("mem:a"), "the outer writer still holds text");
        mem.flushed("outer");
        assert!(!mem.pending("mem:a"));
    }

    #[test]
    fn a_writer_spills_past_the_limit_until_it_is_flushed() {
        let mut mem = IoMem::default();
        assert!(!mem.wrote("w", "file:a", SPILL_UNITS));
        assert!(mem.wrote("w", "file:a", 1));
        mem.spill("file:a");
        assert!(mem.is_spilled("file:a"));
        mem.flushed("w");
        assert!(!mem.is_spilled("file:a"));
    }

    #[test]
    fn a_writer_above_is_found_through_the_chain() {
        let mut mem = IoMem::default();
        mem.wrap("buffered", "osw");
        mem.wrap("osw", "stream");
        assert!(!mem.held_above("stream"));
        mem.wrote("buffered", "mem:a", 1);
        assert!(mem.held_above("stream"));
        assert!(mem.held_above("osw"));
        assert!(!mem.held_above("buffered"));
        assert_eq!(mem.wrapped_chain("buffered"), ["osw", "stream"]);
        assert!(mem.wrapped_chain("stream").is_empty());
    }

    #[test]
    fn an_appending_writer_encodes_after_the_bytes_the_file_held() {
        let mut mem = IoMem::default();
        assert_eq!(mem.prefix("file:a"), (&[][..], 0));
        mem.begin_generation("file:a", vec![1, 2], 2);
        assert_eq!(mem.prefix("file:a"), (&[1u8, 2][..], 2));
        mem.set_published("file:a", 4, 6);
        assert_eq!(mem.published("file:a"), Some((4, 6)));
        mem.truncated("file:a");
        assert_eq!(mem.prefix("file:a"), (&[][..], 0));
        assert_eq!(mem.published("file:a"), None);
    }
}
