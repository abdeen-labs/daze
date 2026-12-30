//! Forwards Daze log warnings and errors to stderr for Xcode console visibility.

use log::{LevelFilter, Log, Metadata, Record};

struct Stderr;

impl Log for Stderr {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // Restrict logging to Daze crates so third-party libraries (such as the HTTP
        // client) cannot leak private feed URLs.
        metadata.target().starts_with("daze")
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            eprintln!("[daze] {}: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

/// Installs the stderr logger if no global logger is already registered.
pub(crate) fn install() {
    if log::set_logger(&Stderr).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
}
