// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The work of the NDI (Network Device Interface) rack that is not for its audio threads. Each transmitter and each receiver
//! has an opener thread (wbs_rackio opener.rs) with one of these clerks:
//!
//! - `TransmitterClerk`: the read buffers, the label and the errors of the input, and the tally that goes into the store.
//! - `ReceiverClerk`: it makes the NDI receiver and lets it go, makes the flow for another width or rate, and saves.
//!
//! Why a separate file: a load of the runtime, a new flow and a save wait for the disk or the network, and the flow of a
//! receiver must move on the clock meanwhile (WardBeckSystems/WBSps.ca-Site-building-tools#64).

use crate::receivers::{needs_receiver, receiver_flow, Input, Output};
use crate::{ndi, receiver_flow_id, state, store, tally};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wbs_rackio::opener::{Clerk, Tried};
use wbs_rackio::{lock, MAXIMUM_BLOCK, MAXIMUM_CHANNELS};

/// What the thread of a transmitter and its clerk share.
#[derive(Default)]
pub(crate) struct TransmitterNews {
    /// The read buffers for the reader that comes next, as many as it has channels.
    pub(crate) buffers: Mutex<Vec<Vec<f32>>>,
    /// A tally that is not in the store yet.
    pub(crate) tally: Mutex<Option<ndi::Tally>>,
}

/// The clerk of transmitter `index` (0 … 3). After `stop` it changes nothing: a new transmitter has its place.
pub(crate) struct TransmitterClerk {
    pub(crate) index: usize,
    pub(crate) news: Arc<TransmitterNews>,
    pub(crate) stop: Arc<AtomicBool>,
}

impl TransmitterClerk {
    /// Takes the input that was tried into the state, or refuses it.
    fn settle_input(&self, entry: &mut Tried) {
        let mut rack = lock(state());
        let transmitter = &mut rack.transmitters[self.index];
        let Some(opened) = &entry.reader else {
            transmitter.error = format!("INPUT: {} not found", entry.source);
            return;
        };
        let channel_count = opened.channels();
        if !(1..=MAXIMUM_CHANNELS).contains(&channel_count) {
            transmitter.error = format!("INPUT: {channel_count} channels (1 … {MAXIMUM_CHANNELS})");
            entry.reader = None;
            return;
        }
        transmitter.flow_label = opened.label();
        (transmitter.channels, transmitter.rate) = (channel_count, opened.rate());
        transmitter.error.clear();
        transmitter.peak.reserve(channel_count);
        *lock(&self.news.buffers) = (0..channel_count).map(|_| Vec::with_capacity(MAXIMUM_BLOCK)).collect();
    }
}

impl Clerk for TransmitterClerk {
    fn settle(&mut self, tried: &mut [Tried]) {
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        // Why not in the pass: in a split Tap the store is in another process.
        let changed = lock(&self.news.tally).take();
        if let Some(changed) = changed {
            tally::transmitter_tally(self.index, changed);
        }
        tried.iter_mut().filter(|entry| entry.is_new).for_each(|entry| self.settle_input(entry));
    }
}

/// What the thread of a receiver and its clerk give to each other. Its lock is held for a moment only, never during a call of
/// the SDK (Software Development Kit).
pub(crate) struct Exchange<Source> {
    /// The source that the thread takes ("": none, or RECEIVE is off).
    pub(crate) joined: String,
    /// The thread has an NDI receiver.
    pub(crate) has_receiver: bool,
    /// The connection was lost: the reason to show.
    pub(crate) is_lost: bool,
    /// A control tool changed the source: it goes into the log and ndi.json.
    pub(crate) is_from_a_tool: bool,
    /// A new NDI receiver, with the source that it was made for.
    pub(crate) made: Option<(String, Source)>,
    pub(crate) gone: Vec<Source>,
    /// A receiver can be advertised: the advertiser is made, so that `advertise` waits for nothing.
    pub(crate) can_advertise: bool,
    /// The width and the rate that the source has, when the flow has others.
    pub(crate) format: Option<(usize, u32)>,
    pub(crate) output: Option<Output>,
    pub(crate) old_outputs: Vec<Output>,
}

impl<Source> Exchange<Source> {
    pub(crate) fn new() -> Self {
        const NAME_ROOM: usize = 256; // an NDI name is shorter, so a change of the source allocates nothing
        Exchange { joined: String::with_capacity(NAME_ROOM), has_receiver: false, is_lost: false, is_from_a_tool: false, made: None, gone: Vec::with_capacity(4), can_advertise: false, format: None, output: None, old_outputs: Vec::with_capacity(4) }
    }
}

/// How the clerk makes an NDI receiver of a source, seen on the network as a name. A test gives its own.
pub(crate) type Open<Source> = fn(&str, &str) -> Result<Source, String>;

/// The clerk of receiver `index` (0 … 3).
pub(crate) struct ReceiverClerk<Source> {
    index: usize,
    exchange: Arc<Mutex<Exchange<Source>>>,
    open: Open<Source>,
    can_advertise: fn() -> bool,
    now: fn() -> Instant,
    /// The source of the last look, for the log.
    joined: String,
    /// The last try to make a receiver.
    tried: Option<Instant>,
}

impl<Source: Input> ReceiverClerk<Source> {
    pub(crate) fn new(index: usize, exchange: &Arc<Mutex<Exchange<Source>>>, open: Open<Source>, can_advertise: fn() -> bool, now: fn() -> Instant) -> Self {
        ReceiverClerk { index, exchange: exchange.clone(), open, can_advertise, now, joined: String::new(), tried: None }
    }

    /// Follows the source of the thread, in the log, and saves the one that a control tool set.
    fn follow(&mut self, joined: String, is_from_a_tool: bool) {
        let number = self.index + 1;
        if is_from_a_tool {
            wbs_log::information("ndi", &format!("NDI RX {number}: a control tool set the source to \"{joined}\""));
            store::save();
        }
        if joined != self.joined {
            if !joined.is_empty() {
                wbs_log::information("ndi", &format!("NDI RX {number}: receiving NDI \"{joined}\" into {}", receiver_flow_id(number)));
            }
            (self.joined, self.tried) = (joined, None);
        }
    }

    /// Shows `error` at the receiver, when it still takes the source. Without a source, a missing receiver is no error.
    fn tell(&self, error: String) {
        let mut rack = lock(state());
        let receiver = &mut rack.receivers[self.index];
        if !self.joined.is_empty() && receiver.enable && receiver.source == self.joined {
            receiver.error = error;
        }
    }

    /// Makes the NDI receiver, at most once a second for the same source.
    fn make_receiver(&mut self) {
        let now = (self.now)();
        if self.tried.is_some_and(|tried| now.saturating_duration_since(tried) < Duration::from_secs(1)) {
            return;
        }
        self.tried = Some(now);
        match (self.open)(&self.joined, &format!("WBS NDI RX {}", self.index + 1)) {
            Ok(mut made) => {
                made.advertise();
                lock(&self.exchange).made = Some((self.joined.clone(), made));
                self.tell(String::new());
            }
            Err(failure) => self.tell(failure),
        }
    }
}

impl<Source: Input> Clerk for ReceiverClerk<Source> {
    fn settle(&mut self, _tried: &mut [Tried]) {
        let can_advertise = (self.can_advertise)();
        let mut exchange = lock(&self.exchange);
        exchange.can_advertise = can_advertise;
        let joined = exchange.joined.clone();
        let (is_lost, is_from_a_tool) = (std::mem::take(&mut exchange.is_lost), std::mem::take(&mut exchange.is_from_a_tool));
        let has_receiver = exchange.has_receiver || exchange.made.is_some();
        let format = exchange.format.take();
        // `drain`: the lists keep their room, so the thread never makes them longer.
        let gone: Vec<Source> = exchange.gone.drain(..).collect();
        let old_outputs: Vec<Output> = exchange.old_outputs.drain(..).collect();
        drop(exchange);
        drop(gone);
        old_outputs.iter().for_each(|output| output.flow.close());
        self.follow(joined, is_from_a_tool);
        if let Some((channel_count, rate)) = format {
            let output = Output::new(receiver_flow(self.index, channel_count, rate));
            lock(&self.exchange).output = Some(output);
        }
        if is_lost {
            self.tell(format!("\"{}\": connection lost", self.joined));
        }
        if !has_receiver && needs_receiver(&self.joined, || can_advertise) {
            self.make_receiver();
        }
    }
}
