// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The transmitters (NDI TX 1 … 4): each reads one MXL flow and sends it as an NDI audio source.
//!
//! Why a separate file: the transmitter thread is one job, apart from the API (lib.rs) and the receivers (rx.rs).
//! lib.rs calls `run` from `post` and `start`. Each 500 ms the thread reads the sender's tally for tally.rs.

use crate::{ndi, st, tally};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wbs_rackio::{lock, peaks, Reader, MAX_BLOCK, MAX_CHANNELS};

/// Stops the thread of transmitter `k` (0 … 3) and starts a new one when the transmitter is on and has an input.
///
/// Why: a change of SEND, INPUT or NAME needs a new NDI sender. A stop flag ends the old thread without a join.
pub(crate) fn run(k: usize) {
    let stop = Arc::new(AtomicBool::new(false));
    let old = lock(st()).tx[k].stop.replace(stop.clone());
    if let Some(s) = old {
        s.store(true, Ordering::Release);
    }
    let (enable, src) = { let g = lock(st()); (g.tx[k].enable, g.tx[k].src.clone()) };
    {
        let mut g = lock(st());
        let t = &mut g.tx[k];
        t.connections = 0;
        t.peak.clear();
        t.error.clear();
        if !enable || src.is_empty() {
            t.channels = 0;
        }
    }
    // A new sender (or none) has no tally yet.
    tally::tx_tally(k, ndi::Tally::default());
    if !enable || src.is_empty() {
        return;
    }
    std::thread::Builder::new().name(format!("ndi-tx{}", k + 1)).spawn(move || worker(k, &stop)).ok();
}

/// Runs transmitter `k` until `stop` is set: it opens the MXL flow, makes the NDI sender and sends each new block.
///
/// Why: the NDI sender must get the flow's audio as it comes. A failed open or sender gives an error in the state,
/// and the thread tries again after 1 s.
fn worker(k: usize, stop: &AtomicBool) {
    let (src, name) = { let g = lock(st()); (g.tx[k].src.clone(), g.tx[k].name.clone()) };
    let mut r: Option<Reader> = None;
    let mut sender: Option<ndi::Sender> = None;
    let mut cursor = 0usize;
    let mut tries = Instant::now() - Duration::from_secs(10);
    let mut counted = Instant::now();
    while !stop.load(Ordering::Acquire) {
        // The install profile allows no transmitter: the thread removes the sender and keeps `enable`.
        if wbs_common::profile::refuse_transmit().is_some() {
            if sender.take().is_some() {
                tally::tx_tally(k, ndi::Tally::default());
            }
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        if r.is_none() && tries.elapsed() >= Duration::from_secs(1) {
            tries = Instant::now();
            match Reader::open(&src) {
                Some(x) if (1..=MAX_CHANNELS).contains(&x.channels()) => {
                    cursor = x.head().unwrap_or(0);
                    let mut g = lock(st());
                    let t = &mut g.tx[k];
                    t.src_label = x.label();
                    t.channels = x.channels();
                    t.rate = x.rate();
                    t.error.clear();
                    r = Some(x);
                }
                Some(x) => lock(st()).tx[k].error = format!("INPUT: {} channels (1 … {MAX_CHANNELS})", x.channels()),
                None => lock(st()).tx[k].error = format!("INPUT: {src} not found"),
            }
        }
        let Some(x) = &r else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if sender.is_none() {
            match ndi::lib() {
                Err(e) => {
                    lock(st()).tx[k].error = e.to_string();
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                Ok(_) => match ndi::Sender::new(&name) {
                    Some(s) => {
                        // Each receiver that connects gets the sender's identity (NDI.WBSps.ca#5).
                        for e in crate::meta::sender_elements(k + 1, &name) {
                            s.add_connection_metadata(&e);
                        }
                        wbs_log::info("ndi", &format!("NDI TX {}: sending {src} as NDI \"{name}\"", k + 1));
                        sender = Some(s);
                    }
                    None => {
                        lock(st()).tx[k].error = "the NDI sender could not be made".into();
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                },
            }
        }
        // Each 500 ms: the receivers that take the sender, and their tally (also while the input is still).
        if let Some(s) = &sender {
            if counted.elapsed() >= Duration::from_millis(500) {
                counted = Instant::now();
                let (c, t) = (s.connections(), s.tally());
                lock(st()).tx[k].connections = c;
                tally::tx_tally(k, t);
            }
        }
        let Some(head) = x.head() else {
            r = None;
            continue;
        };
        let len = x.len().max(1);
        let mut a = (head + len - cursor) % len;
        // The thread fell behind by more than one block: it skips to the newest block, not a long burst.
        if a > MAX_BLOCK {
            cursor = (head + len - MAX_BLOCK) % len;
            a = MAX_BLOCK;
        }
        if a == 0 {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        let block = x.read(cursor, a);
        cursor = (cursor + a) % len;
        if let Some(s) = &sender {
            s.send(x.rate(), &block);
            peaks(&block, &mut lock(st()).tx[k].peak);
        }
    }
}
