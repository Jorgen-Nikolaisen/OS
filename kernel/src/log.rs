//! Leveled kernel logging: `log_info!("subsystem", "fmt", args..)`.
//! The maximum level is set at boot from the `loglevel=` boot argument
//! (error, warn, info, debug, trace). Default: info.

use core::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Level {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
    Trace = 4,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        }
    }

    pub fn from_str(s: &str) -> Option<Level> {
        Some(match s {
            "error" => Level::Error,
            "warn" => Level::Warn,
            "info" => Level::Info,
            "debug" => Level::Debug,
            "trace" => Level::Trace,
            _ => return None,
        })
    }
}

static MAX_LEVEL: AtomicU8 = AtomicU8::new(Level::Info as u8);

pub fn set_max_level(level: Level) {
    MAX_LEVEL.store(level as u8, Ordering::Relaxed);
}

pub fn enabled(level: Level) -> bool {
    level as u8 <= MAX_LEVEL.load(Ordering::Relaxed)
}

#[doc(hidden)]
pub fn __log(level: Level, subsystem: &str, args: core::fmt::Arguments) {
    if !enabled(level) {
        return;
    }
    crate::console::_print(format_args!("[{}][{:>6}] {}\n", level.as_str(), subsystem, args));
}

#[macro_export]
macro_rules! log_error {
    ($sub:expr, $($arg:tt)*) => {
        $crate::log::__log($crate::log::Level::Error, $sub, format_args!($($arg)*))
    };
}
#[macro_export]
macro_rules! log_warn {
    ($sub:expr, $($arg:tt)*) => {
        $crate::log::__log($crate::log::Level::Warn, $sub, format_args!($($arg)*))
    };
}
#[macro_export]
macro_rules! log_info {
    ($sub:expr, $($arg:tt)*) => {
        $crate::log::__log($crate::log::Level::Info, $sub, format_args!($($arg)*))
    };
}
#[macro_export]
macro_rules! log_debug {
    ($sub:expr, $($arg:tt)*) => {
        $crate::log::__log($crate::log::Level::Debug, $sub, format_args!($($arg)*))
    };
}
#[macro_export]
macro_rules! log_trace {
    ($sub:expr, $($arg:tt)*) => {
        $crate::log::__log($crate::log::Level::Trace, $sub, format_args!($($arg)*))
    };
}
