//! The host seams every driver shares.
//!
//! The C frontends print with `printf`, read `gettimeofday` and install a `SIGINT` handler.
//! The port takes the same three facilities as parameters, so a real frontend passes its
//! standard streams and a real signal flag, while tests pass in-memory writers and a fake
//! clock.
//!
//! Installing the signal handler itself is left to the binary: the C `signal(SIGINT, ...)`
//! call is a process-wide side effect that a library cannot own.

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

/// `gettimeofday`, as microseconds since the Unix epoch.
///
/// The perf driver measures whole-run duration with it and the run loop uses it for the
/// once-a-second progress line, exactly like the C frontend. Tests substitute a clock that
/// advances deterministically.
pub trait Clock {
    /// Microseconds since the Unix epoch, like `gettimeofday`'s `tv_sec * 1000000 + tv_usec`.
    fn now_micros(&self) -> u64;
}

/// [`Clock`] backed by the system wall clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_micros(&self) -> u64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(duration) => duration.as_micros() as u64,
            Err(_) => 0,
        }
    }
}

/// Standard streams and the interruption flag handed to a driver.
pub struct Host<'a> {
    /// `stdout` replacement.
    pub out: &'a mut dyn Write,
    /// `stderr` replacement, used for the parser diagnostics `getopt` prints.
    pub err: &'a mut dyn Write,
    /// `gettimeofday` replacement.
    pub clock: &'a dyn Clock,
    /// Whether `SIGINT` has been seen. The C handlers set a static flag.
    pub interrupted: &'a dyn Fn() -> bool,
}

impl<'a> Host<'a> {
    /// Bundles the four host facilities.
    pub fn new(
        out: &'a mut dyn Write,
        err: &'a mut dyn Write,
        clock: &'a dyn Clock,
        interrupted: &'a dyn Fn() -> bool,
    ) -> Self {
        Self {
            out,
            err,
            clock,
            interrupted,
        }
    }
}
