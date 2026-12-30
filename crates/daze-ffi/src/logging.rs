//! Sends the engine's warnings to standard error, where Xcode's console shows them.

use log::{LevelFilter, Log, Metadata, Record};

struct Stderr;

impl Log for Stderr {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // Only Daze's own. Libraries may log what they are working on, and for the HTTP
        // client that is a feed's private address.
        metadata.target().starts_with("daze")
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[daze] {}: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

/// Does nothing if something else in the process has set up logging already.
pub(crate) fn install() {
    if log::set_logger(&Stderr).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
}
