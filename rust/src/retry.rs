// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! A value that loads once, and that tries again after a failure.
//!
//! Why a separate file: ndi.rs loads the NDI (Network Device Interface) runtime with this. Before NDI.WBSps.ca#1, the first failure stayed
//! until the Tap restarted, so a runtime installed after the start was not seen. Now a failed load tries again
//! when its wait is over (30 seconds for the runtime), or at once when the caller forces it (GET /api/ndi).
//! A success stays for the life of the Tap, so the value is `'static` when the cell is a static.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The cell: the loaded value, or the last error and the time of the last try.
///
/// Why: the OnceLock holds only a success, so that a reference to it lives as long as the cell.
pub struct Retry<Value> {
    ok: OnceLock<Value>,
    last: Mutex<(String, Option<Instant>)>,
    every: Duration,
}

impl<Value> Retry<Value> {
    /// Makes an empty cell that tries again `every` after a failure.
    ///
    /// Why: it is a constant function, so that the cell can be a static.
    pub const fn new(every: Duration) -> Retry<Value> {
        Retry { ok: OnceLock::new(), last: Mutex::new((String::new(), None)), every }
    }

    /// Gives the value. When it is not loaded, calls `open` if this is the first try, if the wait is over, or if
    /// `force` is true. Between tries, gives the last error.
    ///
    /// Why: one thread at a time calls `open` (the lock is held), so two threads never load the value twice.
    pub fn get(&self, force: bool, open: impl FnOnce() -> Result<Value, String>) -> Result<&Value, String> {
        if let Some(value) = self.ok.get() {
            return Ok(value);
        }
        let mut last = self.last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(value) = self.ok.get() {
            return Ok(value);
        }
        let due = force || last.1.is_none_or(|tried| tried.elapsed() >= self.every);
        if !due {
            return Err(last.0.clone());
        }
        last.1 = Some(Instant::now());
        match open() {
            Ok(value) => Ok(self.ok.get_or_init(|| value)),
            Err(open_error) => {
                last.0 = open_error.clone();
                Err(open_error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Checks that a failure is kept during the wait, that the next try after the wait loads the value, and that
    /// the value then stays without more tries.
    #[test]
    fn failure_retries_after_the_wait() {
        let retry: Retry<u32> = Retry::new(Duration::from_millis(50));
        let calls = Cell::new(0);
        let fail = || {
            calls.set(calls.get() + 1);
            Err("not installed".to_string())
        };
        assert_eq!(retry.get(false, fail), Err("not installed".into()));
        assert_eq!(retry.get(false, || Ok(7)), Err("not installed".into()), "no try during the wait");
        assert_eq!(calls.get(), 1);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(retry.get(false, || Ok(7)), Ok(&7), "the try after the wait loads it");
        assert_eq!(retry.get(true, || Ok(9)), Ok(&7), "a loaded value stays");
    }

    /// Checks that `force` tries again at once, during the wait.
    #[test]
    fn force_retries_at_once() {
        let retry: Retry<u32> = Retry::new(Duration::from_secs(3600));
        assert!(retry.get(false, || Err("no".into())).is_err());
        assert!(retry.get(false, || Ok(1)).is_err());
        assert_eq!(retry.get(true, || Ok(1)), Ok(&1));
    }
}
