// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The transmitters (`NDI TX 1 … 4`): each reads one MXL (Media eXchange Layer) flow and sends it as an NDI (Network
//! Device Interface) audio source.
//!
//! Why a separate file: the transmitter thread is one job, apart from the API (Application Programming Interface,
//! lib.rs) and the receivers (receivers.rs). lib.rs calls `run` from `post` and `start`. Each 500 milliseconds the thread
//! reads the sender's tally for tally.rs.

use crate::{ndi, state, tally};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wbs_rackio::{lock, peaks_at_rate, Reader, MAX_BLOCK, MAX_CHANNELS};

/// Stops the thread of transmitter `index` (0 … 3) and starts a new one when the transmitter is on and has an input.
///
/// Why: a change of SEND, INPUT or NAME needs a new NDI sender. A stop flag ends the old thread without a join.
pub(crate) fn run(index: usize) {
    let stop = Arc::new(AtomicBool::new(false));
    let old = lock(state()).transmitters[index].stop.replace(stop.clone());
    if let Some(old_stop) = old {
        old_stop.store(true, Ordering::Release);
    }
    let (enable, flow) = {
        let rack = lock(state());
        (rack.transmitters[index].enable, rack.transmitters[index].flow.clone())
    };
    {
        let mut rack = lock(state());
        let transmitter = &mut rack.transmitters[index];
        transmitter.connections = 0;
        transmitter.peak.clear();
        transmitter.error.clear();
        if !enable || flow.is_empty() {
            transmitter.channels = 0;
        }
    }
    // A new sender (or none) has no tally yet.
    tally::transmitter_tally(index, ndi::Tally::default());
    if !enable || flow.is_empty() {
        return;
    }
    std::thread::Builder::new().name(format!("ndi-tx{}", index + 1)).spawn(move || worker(index, &stop)).ok();
}

/// Runs transmitter `index` until `stop` is set: it opens the MXL flow, makes the NDI sender and sends each new block.
///
/// Why: the NDI sender must get the flow's audio as it comes. A failed open or sender gives an error in the state,
/// and the thread tries again after 1 second.
fn worker(index: usize, stop: &AtomicBool) {
    let (flow, name) = {
        let rack = lock(state());
        (rack.transmitters[index].flow.clone(), rack.transmitters[index].name.clone())
    };
    let mut reader: Option<Reader> = None;
    let mut sender: Option<ndi::Sender> = None;
    let mut cursor = 0usize;
    let mut tries = Instant::now() - Duration::from_secs(10);
    let mut counted = Instant::now();
    while !stop.load(Ordering::Acquire) {
        // The install profile allows no transmitter: the thread removes the sender and keeps `enable`.
        if wbs_common::profile::refuse_transmit().is_some() {
            if sender.take().is_some() {
                tally::transmitter_tally(index, ndi::Tally::default());
            }
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        if reader.is_none() && tries.elapsed() >= Duration::from_secs(1) {
            tries = Instant::now();
            match Reader::open(&flow) {
                Some(opened) if (1..=MAX_CHANNELS).contains(&opened.channels()) => {
                    cursor = opened.head().unwrap_or(0);
                    let mut rack = lock(state());
                    let transmitter = &mut rack.transmitters[index];
                    transmitter.flow_label = opened.label();
                    transmitter.channels = opened.channels();
                    transmitter.rate = opened.rate();
                    transmitter.error.clear();
                    reader = Some(opened);
                }
                Some(opened) => lock(state()).transmitters[index].error = format!("INPUT: {} channels (1 … {MAX_CHANNELS})", opened.channels()),
                None => lock(state()).transmitters[index].error = format!("INPUT: {flow} not found"),
            }
        }
        let Some(input) = &reader else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if sender.is_none() {
            match ndi::runtime() {
                Err(load_error) => {
                    lock(state()).transmitters[index].error = load_error.to_string();
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                Ok(_) => match ndi::Sender::new(&name) {
                    Some(made) => {
                        // Each receiver that connects gets the sender's identity (NDI.WBSps.ca#5).
                        for element in crate::meta::sender_elements(index + 1, &name) {
                            made.add_connection_metadata(&element);
                        }
                        wbs_log::info("ndi", &format!("NDI TX {}: sending {flow} as NDI \"{name}\"", index + 1));
                        sender = Some(made);
                    }
                    None => {
                        lock(state()).transmitters[index].error = "the NDI sender could not be made".into();
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                },
            }
        }
        // Each 500 milliseconds: the receivers that take the sender, and their tally (also while the input is still).
        if let Some(made) = &sender {
            if counted.elapsed() >= Duration::from_millis(500) {
                counted = Instant::now();
                let (connections, current_tally) = (made.connections(), made.tally());
                lock(state()).transmitters[index].connections = connections;
                tally::transmitter_tally(index, current_tally);
            }
        }
        let Some(head) = input.head() else {
            reader = None;
            continue;
        };
        let ring_length = input.len().max(1);
        let mut available = (head + ring_length - cursor) % ring_length;
        // The thread fell behind by more than one block: it skips to the newest block, not a long burst.
        if available > MAX_BLOCK {
            cursor = (head + ring_length - MAX_BLOCK) % ring_length;
            available = MAX_BLOCK;
        }
        if available == 0 {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        let block = input.read(cursor, available);
        cursor = (cursor + available) % ring_length;
        if let Some(made) = &sender {
            made.send(input.rate(), &block);
            peaks_at_rate(&block, &mut lock(state()).transmitters[index].peak, input.rate());
        }
    }
}
