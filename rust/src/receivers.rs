// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The receivers (`NDI RX 1 … 4`): each takes one NDI (Network Device Interface) source and writes its audio into the
//! MXL (Media eXchange Layer) pool as wbs-ndi-rx<n>.
//!
//! Why a separate file: the receiver thread and its flow are one job, apart from the API (Application Programming
//! Interface, lib.rs) and the transmitters (transmitters.rs). lib.rs calls `run` from `start`; the thread follows
//! RECEIVE and SOURCE by itself. Each 500 milliseconds the thread sends the receiver's tally upstream (tally.rs sets
//! it: PROGRAM while the flow is routed live).
//!
//! Each receiver is advertised on the NDI Discovery Server, when one is configured. An NDI control tool can then
//! connect it: the new source goes into SOURCE and RECEIVE goes on, as a pick on the face does. A disconnect from the
//! tool is NO SOURCE (NDI.WBSps.ca#8).
//!
//! The opener thread (ndi-rx-<n>-open: clerk.rs) makes the NDI receiver and the flow, and saves, so that a pass opens no file
//! (WardBeckSystems/WBSps.ca-Site-building-tools#64).

use crate::fifo::Fifo;
use crate::clerk::{Exchange, ReceiverClerk};
use crate::{ndi, receiver_flow_id, receiver_label, state, ReceiverState};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wbs_mxl::{engine, media_now, ClockedWriter, MxlFlow};
use wbs_rackio::block_loop::{self, BlockWorker, Every};
use wbs_rackio::opener::Opener;
use wbs_rackio::{hold_peak, lock, MAXIMUM_BLOCK, MAXIMUM_CHANNELS, RING_SECONDS};

/// Gives the MXL flow of receiver `index` (0 … 3) at `channel_count` channels and `rate` hertz. It makes a new flow
/// when the width or the rate changes; the clerk closes the old one when the thread has given it back.
///
/// Why: an MXL flow has a fixed width and rate. The receiver's flow must follow the NDI source's audio.
pub(crate) fn receiver_flow(index: usize, channel_count: usize, rate: u32) -> Arc<MxlFlow> {
    {
        let rack = lock(state());
        if let Some(flow) = &rack.receivers[index].flow {
            if flow.channel_count == channel_count && flow.sample_rate == rate {
                return flow.clone();
            }
        }
    }
    let mxl_engine = engine();
    let flow = Arc::new(MxlFlow::new(
        &mxl_engine.shared_memory_base_folder(),
        &mxl_engine.domain_id(),
        &receiver_flow_id(index + 1),
        &receiver_label(index + 1),
        rate,
        channel_count,
        rate as usize * RING_SECONDS,
        256,
        "rack",
    ));
    wbs_mxl::register_flow(flow.clone());
    let mut rack = lock(state());
    rack.receivers[index].flow = Some(flow.clone());
    rack.receivers[index].peak.reserve(channel_count);
    rack.receivers[index].channels = channel_count;
    rack.receivers[index].rate = rate;
    flow
}

/// Clears the live values that belong to the receiver's source.
///
/// Why: after a change of SOURCE or RECEIVE, the levels, the slips and above all the identity of the old source must
/// not stay (the loop guards read the identity).
pub(crate) fn forget_source(receiver: &mut ReceiverState) {
    receiver.last = None;
    receiver.connections = 0;
    receiver.peak.clear();
    receiver.error.clear();
    receiver.slips = 0;
    receiver.buffer_milliseconds = 0;
    receiver.sender = None;
    receiver.audio_latency_milliseconds = None;
}

/// Takes the source that a control tool gave to the receiver ("": it took the source away): SOURCE and RECEIVE change
/// as they do for a pick on the face.
///
/// Why: NDI.WBSps.ca#8. The face, the saved settings and the signal path must show what the receiver takes.
fn take_source(receiver: &mut ReceiverState, source: &str) {
    receiver.source = source.to_string();
    receiver.enable = !source.is_empty();
    forget_source(receiver);
}

/// Gives the time from the sender's `timestamp` until a frame that now waits `waiting_milliseconds` in the buffer is
/// written, in milliseconds. None: the sender gives no timestamp, or its clock is too far from this one to mean a time.
///
/// Why: video.rs delays the video by the difference of this and the gateway's video time, both from the sender's
/// timestamps.
pub(crate) fn audio_latency(timestamp: i64, now: SystemTime, waiting_milliseconds: f64) -> Option<f64> {
    if timestamp == ndi::TIMESTAMP_UNKNOWN {
        return None;
    }
    let now = now.duration_since(UNIX_EPOCH).ok()?.as_nanos() as i64 / 100;
    let latency = (now - timestamp) as f64 / 10_000.0 + waiting_milliseconds;
    (0.0..2000.0).contains(&latency).then_some(latency)
}

/// Starts the thread of receiver `index` (0 … 3). A second call does nothing.
///
/// Why: one thread for each slot, for as long as the Tap runs. The thread runs also when the receiver is off, because
/// it writes silence into the flow. The NDI receiver is there only when it is needed (`needs_receiver`).
pub(crate) fn run(index: usize) {
    static STARTED: [Once; crate::SLOTS] = [Once::new(), Once::new(), Once::new(), Once::new()];
    STARTED[index].call_once(|| {
        std::thread::Builder::new().name(format!("ndi-rx-{}", index + 1)).spawn(move || worker(index)).ok();
    });
}

/// The pacing step: the loop writes when at least 5 milliseconds of samples are due.
///
/// Why: the ring moves in small even steps on the clock; the NDI capture waits at most this long for a frame.
const TICK_MILLISECONDS: u32 = 5;

/// Tells if a slot needs an NDI receiver object: it takes a source, or a control tool can see it and give it one.
///
/// Why: a receiver that is off and that nobody can see still cost 5 % of one core and thousands of wakes each second,
/// four times over (Ward-Beck-Audio-Tap#38). `can_advertise` is asked only when there is no source.
pub(crate) fn needs_receiver(source: &str, can_advertise: impl FnOnce() -> bool) -> bool {
    !source.is_empty() || can_advertise()
}

/// What a receiver does with its NDI source. Why: a test drives the receiver with a source of its own, with no NDI runtime.
pub(crate) trait Input: Send + 'static {
    fn source_change(&self) -> Option<String>;
    fn connect(&self, source: &str);
    fn capture(&self, timeout_milliseconds: u32, audio: &mut ndi::Audio) -> Result<Option<ndi::Frame>, ndi::Lost>;
    fn advertise(&mut self) -> bool;
    fn connections(&self) -> i32;
    fn set_tally(&self, tally: ndi::Tally) -> bool;
}

impl Input for ndi::Receiver {
    fn source_change(&self) -> Option<String> {
        ndi::Receiver::source_change(self)
    }
    fn connect(&self, source: &str) {
        ndi::Receiver::connect(self, source);
    }
    fn capture(&self, timeout_milliseconds: u32, audio: &mut ndi::Audio) -> Result<Option<ndi::Frame>, ndi::Lost> {
        ndi::Receiver::capture(self, timeout_milliseconds, audio)
    }
    fn advertise(&mut self) -> bool {
        ndi::Receiver::advertise(self)
    }
    fn connections(&self) -> i32 {
        ndi::Receiver::connections(self)
    }
    fn set_tally(&self, tally: ndi::Tally) -> bool {
        ndi::Receiver::set_tally(self, tally)
    }
}

/// Makes the NDI receiver of `source`, seen on the network as `name`, or gives the reason why not.
fn open_ndi_receiver(source: &str, name: &str) -> Result<ndi::Receiver, String> {
    ndi::runtime()?;
    ndi::Receiver::new(source, name).ok_or_else(|| format!("could not receive \"{source}\""))
}

/// The flow of a receiver with the buffers of its width and rate. The clerk makes it.
pub(crate) struct Output {
    pub(crate) flow: Arc<MxlFlow>,
    fifo: Fifo,
    /// The block that goes into the flow, kept from block to block.
    samples: Vec<Vec<f64>>,
}

impl Output {
    pub(crate) fn new(flow: Arc<MxlFlow>) -> Output {
        let samples = (0..flow.channel_count).map(|_| Vec::with_capacity(MAXIMUM_BLOCK)).collect();
        Output { fifo: Fifo::new(flow.channel_count, flow.sample_rate), flow, samples }
    }
}

/// The clocks of a receiver: the monotonic one and the media clock. A test gives its own.
#[derive(Clone, Copy)]
struct Clocks {
    now: fn() -> Instant,
    media_now: fn(u32) -> u64,
}

/// What the thread of a receiver keeps from one pass to the next.
///
/// Why: `pass` does one step and comes back, so a test can drive the receiver one pass at a time.
struct Taker<Source> {
    index: usize,
    clocks: Clocks,
    output: Output,
    writer: ClockedWriter,
    /// The slips of the earlier buffers and writers of this thread (a format change makes new ones).
    slips_before: u64,
    receiver: Option<Source>,
    /// The newest frame of the source, kept from frame to frame.
    audio: ndi::Audio,
    /// The source that the NDI receiver is set to ("": none, or RECEIVE is off).
    joined: String,
    /// The tally that went upstream on this receiver (None: not sent yet; a new receiver sends again).
    sent: Option<ndi::Tally>,
    /// The width and the rate that the clerk was asked for.
    asked_format: Option<(usize, u32)>,
    quiet: Instant,
    counts: Every,
    /// Each second the clerk looks if the receiver is needed.
    looks: Every,
    opener: Opener,
    exchange: Arc<Mutex<Exchange<Source>>>,
}

impl<Source: Input> Taker<Source> {
    /// Makes the receiver of slot `index` with its flow: silence at 48 kHz stereo until a source sets its width and rate.
    fn new(index: usize, clocks: Clocks, opener: Opener, exchange: &Arc<Mutex<Exchange<Source>>>) -> Self {
        let (channel_count, rate) = {
            let rack = lock(state());
            let receiver = &rack.receivers[index];
            (receiver.channels.max(2), if receiver.rate == 0 { 48000 } else { receiver.rate })
        };
        let mut counts = Every::new(Duration::from_millis(500));
        counts.due((clocks.now)()); // the first count comes after 500 milliseconds
        Taker {
            index,
            clocks,
            output: Output::new(receiver_flow(index, channel_count, rate)),
            writer: ClockedWriter::default(),
            slips_before: 0,
            receiver: None,
            audio: ndi::Audio::default(),
            joined: String::with_capacity(256),
            sent: None,
            asked_format: None,
            quiet: (clocks.now)(),
            counts,
            looks: Every::new(Duration::from_secs(1)),
            opener,
            exchange: exchange.clone(),
        }
    }

    /// Takes the source of the state, or the one that a control tool set inside the SDK (Software Development Kit) into SOURCE and RECEIVE.
    fn follow_source(&mut self) {
        let change = self.receiver.as_ref().and_then(Input::source_change).filter(|name| *name != self.joined);
        let is_changed = {
            let mut rack = lock(state());
            let settings = &mut rack.receivers[self.index];
            if let Some(name) = &change {
                take_source(settings, name);
            }
            let wanted = if settings.enable { settings.source.as_str() } else { "" };
            let is_changed = wanted != self.joined || change.is_some();
            if is_changed {
                self.joined.clear();
                self.joined.push_str(wanted);
                forget_source(settings);
            }
            is_changed
        };
        if !is_changed {
            return;
        }
        // A control tool's change is already made in the SDK.
        if let Some(connected) = self.receiver.as_ref().filter(|_| change.as_ref() != Some(&self.joined)) {
            connected.connect(&self.joined);
        }
        {
            let mut exchange = lock(&self.exchange);
            exchange.joined.clone_from(&self.joined);
            exchange.is_from_a_tool |= change.is_some();
        }
        self.looks.now();
        // The new source starts with an empty buffer and no slips.
        self.output.fifo.clear();
        self.writer = ClockedWriter::default();
        self.slips_before = 0;
    }

    /// Takes what the clerk made, and gives it what is needed no more.
    fn meet_clerk(&mut self) {
        let mut exchange = lock(&self.exchange);
        if let Some((source, made)) = exchange.made.take() {
            if source != self.joined {
                made.connect(&self.joined); // the source changed meanwhile
            }
            self.receiver = Some(made);
            self.sent = None;
        }
        if let Some(output) = exchange.output.take() {
            let old = std::mem::replace(&mut self.output, output);
            self.slips_before += self.writer.slips + old.fifo.underruns + old.fifo.overruns;
            self.writer = ClockedWriter::default();
            self.asked_format = None;
            exchange.old_outputs.push(old);
            self.opener.ask();
        }
        if self.looks.due((self.clocks.now)()) {
            if self.joined.is_empty() && !exchange.can_advertise {
                exchange.gone.extend(self.receiver.take());
            }
            self.opener.ask();
        }
        exchange.has_receiver = self.receiver.is_some();
    }

    /// Waits for the next frame of the source, at most `TICK_MILLISECONDS`. Gives true when audio came: it is in `audio`.
    fn capture(&mut self) -> bool {
        let Some(receiver) = &self.receiver else { return false };
        match receiver.capture(TICK_MILLISECONDS, &mut self.audio) {
            Ok(Some(ndi::Frame::Audio)) => true,
            Ok(Some(ndi::Frame::Meta(xml))) => {
                // The source's identity comes once on each connect (meta.rs, NDI.WBSps.ca#5).
                if let Some(identity) = crate::meta::parse(&xml) {
                    lock(state()).receivers[self.index].sender = Some(identity);
                }
                false
            }
            Ok(None) => false,
            Err(ndi::Lost) => {
                let mut exchange = lock(&self.exchange);
                exchange.gone.extend(self.receiver.take());
                (exchange.has_receiver, exchange.is_lost) = (false, true);
                self.opener.ask();
                false
            }
        }
    }

    /// Puts the frame that came into the buffer. A frame of another width or rate asks the clerk for a flow like it; the frames until
    /// that is there are not heard, and the flow goes on with silence.
    fn take_audio(&mut self) {
        let audio = &self.audio;
        let channel_count = audio.channels.len().min(MAXIMUM_CHANNELS);
        let Output { flow, fifo, .. } = &mut self.output;
        self.quiet = (self.clocks.now)();
        if channel_count != flow.channel_count || audio.rate != flow.sample_rate {
            let format = Some((channel_count, audio.rate));
            if self.asked_format != format {
                self.asked_format = format;
                lock(&self.exchange).format = format;
                self.opener.ask();
            }
            fifo.clear();
            return;
        }
        fifo.push(&audio.channels[..channel_count]);
        let waiting = fifo.sample_count() as f64 * 1000.0 / flow.sample_rate as f64;
        let mut rack = lock(state());
        let receiver = &mut rack.receivers[self.index];
        if let Some(measured) = audio_latency(audio.timestamp, SystemTime::now(), waiting) {
            let smoothed = &mut receiver.audio_latency_milliseconds;
            *smoothed = Some(smoothed.map_or(measured, |before| before + (measured - before) / 64.0));
        }
        receiver.peak.resize(channel_count, 0.0);
        for (held_peak, channel) in receiver.peak.iter_mut().zip(&audio.channels) {
            hold_peak(held_peak, channel.iter().map(|sample| *sample as f32), channel.len(), audio.rate);
        }
        receiver.last = Some(self.quiet);
    }

    /// No audio came: the held peaks fall.
    fn let_peaks_fall(&mut self) {
        let now = (self.clocks.now)();
        if now.saturating_duration_since(self.quiet) < Duration::from_millis(20) {
            return;
        }
        self.quiet = now;
        for peak in lock(state()).receivers[self.index].peak.iter_mut() {
            *peak *= 0.9;
        }
    }

    /// The pacing: writes the samples that are due on the clock, from the buffer.
    fn write_due(&mut self) {
        let Output { flow, fifo, samples } = &mut self.output;
        let now = (self.clocks.media_now)(flow.sample_rate);
        let due = self.writer.due(now, flow.sample_rate).min(MAXIMUM_BLOCK);
        if due < (flow.sample_rate * TICK_MILLISECONDS / 1000) as usize {
            return;
        }
        fifo.take_into(due, samples);
        self.writer.write_at(flow, now, samples);
        let mut rack = lock(state());
        rack.receivers[self.index].slips = self.slips_before + self.writer.slips + fifo.underruns + fifo.overruns;
        rack.receivers[self.index].buffer_milliseconds = (fifo.sample_count() as f64 * 1000.0 / flow.sample_rate as f64).round() as u32;
    }

    /// Each 500 milliseconds: the tally goes upstream, and the connections and the advertising into the state.
    fn count(&mut self) {
        if !self.counts.due((self.clocks.now)()) {
            return;
        }
        let real = lock(state()).receivers[self.index].tally;
        // a held TEST adds PROGRAM; the real tally is back when it ends (XTM (Ward-Beck XTM console) issue 449)
        let want = crate::tally::sent(real, crate::tally::tested(self.index + 1));
        // The SDK keeps the tally and sends it again on each connect, so only a change goes out.
        if let Some(connected) = self.receiver.as_ref().filter(|_| self.sent != Some(want)) {
            connected.set_tally(want);
            self.sent = Some(want);
        }
        let connections = self.receiver.as_ref().map_or(0, Input::connections);
        // Tried again until it succeeds: a runtime or a discovery server can come later. Only with the advertiser that the
        // clerk made: to make one can wait.
        let can_advertise = lock(&self.exchange).can_advertise;
        let advertised = can_advertise && self.receiver.as_mut().is_some_and(Input::advertise);
        let mut rack = lock(state());
        rack.receivers[self.index].connections = connections;
        rack.receivers[self.index].advertised = advertised;
    }
}

impl<Source: Input> BlockWorker for Taker<Source> {
    /// Follows the source, and takes what the clerk made.
    fn rewire(&mut self) {
        self.follow_source();
        self.meet_clerk();
    }

    /// Takes the next frame of the source into the buffer and writes the samples that are due. Gives the time to wait
    /// before the next pass: with a receiver none, because the wait is in its capture.
    fn mix_block(&mut self) -> Duration {
        let wait = if self.receiver.is_some() { Duration::ZERO } else { wbs_rackio::pace::MIXER_REST };
        if self.capture() {
            self.take_audio();
        } else {
            self.let_peaks_fall();
        }
        self.write_due();
        self.count();
        self.opener.meet(|_, opened| Some(opened)); // wakes the clerk when there is work for it
        wait
    }
}

/// Runs receiver `index`: it takes the audio frames of the NDI source into its buffer (fifo.rs). Each 5 milliseconds it
/// writes the due samples from the buffer into the flow, on the TAI (International Atomic Time) clock (silence when the
/// buffer is empty or no source is set).
///
/// Why: the router and the meters read the flow on the clock. The flow must move also without a source, and the
/// network's jitter must not reach the ring (NDI.WBSps.ca#2). The loop is the shared one of wbs_rackio, at ordinary
/// priority as always.
fn worker(index: usize) {
    let exchange = Arc::new(Mutex::new(Exchange::new()));
    let clerk = ReceiverClerk::new(index, &exchange, open_ndi_receiver, ndi::can_advertise, Instant::now);
    let opener = Opener::start(&format!("ndi-rx-{}-open", index + 1), 0, clerk);
    block_loop::run_at_ordinary_priority(|| Taker::new(index, Clocks { now: Instant::now, media_now }, opener, &exchange), None);
}

/// The recorded blocks of a run, the proof that a warm pass allocates nothing, and what comes later.
#[cfg(test)]
#[path = "receiver_tests.rs"]
pub(crate) mod receiver_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks the audio time: the age of the timestamp plus the buffer; no value without a timestamp or for a clock that
    /// is far off.
    #[test]
    fn the_audio_time_is_counted_from_the_senders_timestamp() {
        let now = UNIX_EPOCH + Duration::from_secs(1000);
        let sent = 1000 * 10_000_000 - 300_000;
        assert_eq!(audio_latency(sent, now, 40.0), Some(70.0));
        assert_eq!(audio_latency(ndi::TIMESTAMP_UNKNOWN, now, 40.0), None);
        assert_eq!(audio_latency(sent - 100_000_000, now, 40.0), None);
    }

    /// A slot with no source and no way for a control tool to give it one makes no receiver; a picked source or a
    /// Discovery Server makes one. Why: Ward-Beck-Audio-Tap#38.
    #[test]
    fn a_receiver_is_made_only_when_needed() {
        assert!(!needs_receiver("", || false));
        assert!(needs_receiver("", || true), "a control tool can see it");
        assert!(needs_receiver("ELSEWHERE (STUDIO A)", || panic!("not asked with a source")));
    }

    /// Checks that a source from a control tool turns RECEIVE on, a disconnect turns it off, and both clear the old
    /// source's identity (NDI.WBSps.ca#8).
    #[test]
    fn a_control_tools_source_is_taken_as_a_pick() {
        let mut receiver = ReceiverState { slips: 3, sender: Some(crate::meta::SenderId { device_id: "old".into(), transmitter: 1 }), ..Default::default() };
        take_source(&mut receiver, "ELSEWHERE (STUDIO A)");
        assert_eq!((receiver.source.as_str(), receiver.enable, receiver.slips), ("ELSEWHERE (STUDIO A)", true, 0));
        assert_eq!(receiver.sender, None);
        take_source(&mut receiver, "");
        assert_eq!((receiver.source.as_str(), receiver.enable), ("", false));
    }
}
