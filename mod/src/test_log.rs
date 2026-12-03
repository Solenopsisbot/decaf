//! The jars' `System.out` as the mod logs it, for tests that need the order of what Java printed
//! across several calls: the bridge sends a jar's output to the log after each call
//! (`log_stdout`, `live_menu::prepare`), so the jar's own buffer keeps only the last call's.

use std::sync::Mutex;

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            LINES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(record.args().to_string());
        }
    }
    fn flush(&self) {}
}

/// Start capturing (once per test process).
pub(crate) fn install() {
    static CAPTURE: Capture = Capture;
    if log::set_logger(&CAPTURE).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
}

/// Take, in order, every captured line jar `id` printed that `wanted` keeps (tests run in
/// parallel and share the log, so a test takes only its own lines).
pub(crate) fn take_printed(id: &str, wanted: impl Fn(&str) -> bool) -> Vec<String> {
    let prefix = format!("{}: {id}: ", crate::LOG);
    let mut lines = LINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut taken = Vec::new();
    lines.retain(|line| match line.strip_prefix(&prefix) {
        Some(printed) if wanted(printed) => {
            taken.push(printed.to_owned());
            false
        }
        _ => true,
    });
    taken
}
