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
use wbs_rackio::block_loop::{BlockWorker, Every};
use wbs_rackio::{lock, peaks_at_rate, Reader, MAXIMUM_BLOCK, MAXIMUM_CHANNELS};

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

/// What a transmitter does with its sender. Why: a test drives the transmitter with a sender of its own, with no NDI
/// runtime.
trait Output {
    fn add_connection_metadata(&self, element: &str);
    fn send(&self, rate: u32, channels: &[Vec<f32>]);
    fn connections(&self) -> i32;
    fn tally(&self) -> ndi::Tally;
}

impl Output for ndi::Sender {
    fn add_connection_metadata(&self, element: &str) {
        ndi::Sender::add_connection_metadata(self, element);
    }
    fn send(&self, rate: u32, channels: &[Vec<f32>]) {
        ndi::Sender::send(self, rate, channels);
    }
    fn connections(&self) -> i32 {
        ndi::Sender::connections(self)
    }
    fn tally(&self) -> ndi::Tally {
        ndi::Sender::tally(self)
    }
}

/// Makes the NDI sender named `name`, or gives the error text of this transmitter.
fn open_ndi_sender(name: &str) -> Result<ndi::Sender, String> {
    ndi::runtime().map_err(|load_error| load_error.to_string())?;
    ndi::Sender::new(name).ok_or_else(|| "the NDI sender could not be made".into())
}

/// What the transmitter keeps from one pass to the next.
///
/// Why: `pass` (wbs_rackio `BlockWorker`) sends one block and comes back, so a test can drive the transmitter one pass
/// at a time.
struct Transmitter<Sender> {
    /// The slot, 0 … 3.
    index: usize,
    flow: String,
    name: String,
    /// The NDI sender. It is declared before the reader, so that it is let go first.
    sender: Option<Sender>,
    reader: Option<Reader>,
    /// The read position in the ring of the input.
    cursor: usize,
    /// Opens the flow that is missing, at most once a second.
    tries: Every,
    /// Reads the connections and the tally, each 500 milliseconds.
    counts: Every,
    /// Set by `rewire` when this pass must not send: the wait of the pass.
    hold: Option<Duration>,
    /// Gives why the install profile allows no transmitter now. A test gives its own.
    refuse: fn() -> Option<String>,
    /// Makes the sender. A test gives its own.
    open_sender: fn(&str) -> Result<Sender, String>,
}

impl<Sender: Output> Transmitter<Sender> {
    /// Makes the transmitter of slot `index` with its flow and name of now, with nothing open yet.
    fn new(index: usize, open_sender: fn(&str) -> Result<Sender, String>) -> Self {
        let (flow, name) = {
            let rack = lock(state());
            (rack.transmitters[index].flow.clone(), rack.transmitters[index].name.clone())
        };
        let mut counts = Every::new(Duration::from_millis(500));
        counts.due(Instant::now()); // the first count comes after 500 milliseconds
        Transmitter { index, flow, name, sender: None, reader: None, cursor: 0, tries: Every::new(Duration::from_secs(1)), counts, hold: None, refuse: wbs_common::profile::refuse_transmit, open_sender }
    }

    /// Removes the sender while the install profile allows no transmitter (`enable` stays). Gives true then.
    fn refused(&mut self) -> bool {
        if (self.refuse)().is_none() {
            return false;
        }
        if self.sender.take().is_some() {
            tally::transmitter_tally(self.index, ndi::Tally::default());
        }
        true
    }

    /// Opens the MXL flow that is missing, at most once a second.
    fn open_flow(&mut self) {
        if self.reader.is_some() || !self.tries.due(Instant::now()) {
            return;
        }
        match Reader::open(&self.flow) {
            Some(opened) if (1..=MAXIMUM_CHANNELS).contains(&opened.channels()) => self.take_flow(opened),
            Some(opened) => lock(state()).transmitters[self.index].error = format!("INPUT: {} channels (1 … {MAXIMUM_CHANNELS})", opened.channels()),
            None => lock(state()).transmitters[self.index].error = format!("INPUT: {} not found", self.flow),
        }
    }

    /// Takes the flow that was just opened, from its head.
    fn take_flow(&mut self, opened: Reader) {
        self.cursor = opened.head().unwrap_or(0);
        let mut rack = lock(state());
        let transmitter = &mut rack.transmitters[self.index];
        transmitter.flow_label = opened.label();
        transmitter.channels = opened.channels();
        transmitter.rate = opened.rate();
        transmitter.error.clear();
        self.reader = Some(opened);
    }

    /// Makes the sender when there is none. Gives false (with the error in the state) when it could not be made.
    fn ensure_sender(&mut self) -> bool {
        if self.sender.is_some() {
            return true;
        }
        match (self.open_sender)(&self.name) {
            Ok(made) => {
                // Each receiver that connects gets the sender's identity (NDI.WBSps.ca#5).
                for element in crate::meta::sender_elements(self.index + 1, &self.name) {
                    made.add_connection_metadata(&element);
                }
                wbs_log::information("ndi", &format!("NDI TX {}: sending {} as NDI \"{}\"", self.index + 1, self.flow, self.name));
                self.sender = Some(made);
                true
            }
            Err(error) => {
                lock(state()).transmitters[self.index].error = error;
                false
            }
        }
    }

    /// Each 500 milliseconds: the receivers that take the sender, and their tally (also while the input is still).
    fn count_receivers(&mut self) {
        let Some(made) = &self.sender else { return };
        if !self.counts.due(Instant::now()) {
            return;
        }
        let (connections, current_tally) = (made.connections(), made.tally());
        lock(state()).transmitters[self.index].connections = connections;
        tally::transmitter_tally(self.index, current_tally);
    }

    /// Gets the flow and the sender ready. Gives the wait of a pass that has nothing to send with.
    fn prepare(&mut self) -> Option<Duration> {
        if self.refused() {
            return Some(Duration::from_millis(250));
        }
        self.open_flow();
        if self.reader.is_none() {
            return Some(Duration::from_millis(50));
        }
        if !self.ensure_sender() {
            return Some(Duration::from_secs(1));
        }
        self.count_receivers();
        None
    }

    /// Sends the new frames of the flow as one block. Gives the time to wait before the next pass.
    fn send_block(&mut self) -> Duration {
        let Some(input) = &self.reader else { return Duration::ZERO };
        let Some(head) = input.head() else {
            self.reader = None;
            return Duration::ZERO;
        };
        let ring_length = input.ring_length().max(1);
        let mut available = (head + ring_length - self.cursor) % ring_length;
        // The thread fell behind by more than one block: it skips to the newest block, not a long burst.
        if available > MAXIMUM_BLOCK {
            self.cursor = (head + ring_length - MAXIMUM_BLOCK) % ring_length;
            available = MAXIMUM_BLOCK;
        }
        if available == 0 {
            return Duration::from_millis(2);
        }
        let block = input.read(self.cursor, available);
        self.cursor = (self.cursor + available) % ring_length;
        if let Some(made) = &self.sender {
            made.send(input.rate(), &block);
            peaks_at_rate(&block, &mut lock(state()).transmitters[self.index].peak, input.rate());
        }
        Duration::ZERO
    }
}

impl<Sender: Output> BlockWorker for Transmitter<Sender> {
    /// Follows the install profile, opens the flow and makes the sender that are missing, and reads the tally.
    fn rewire(&mut self) {
        self.hold = self.prepare();
    }

    /// Sends the new block, when `rewire` got everything ready. Gives the time to wait before the next pass.
    fn mix_block(&mut self) -> Duration {
        match self.hold.take() {
            Some(wait) => wait,
            None => self.send_block(),
        }
    }
}

/// Runs transmitter `index` until `stop` is set: each pass opens the MXL flow, makes the NDI sender and sends the new
/// block.
///
/// Why: the NDI sender must get the flow's audio as it comes. A failed open or sender gives an error in the state,
/// and the thread tries again after 1 second. Why not `block_loop::run`: it asks real-time priority, and this thread
/// runs at normal priority.
fn worker(index: usize, stop: &AtomicBool) {
    let mut transmitter = Transmitter::new(index, open_ndi_sender);
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(transmitter.pass());
    }
}

/// The tests of the passes of a transmitter, sample by sample.
#[cfg(test)]
#[path = "transmitter_tests.rs"]
mod tests;
