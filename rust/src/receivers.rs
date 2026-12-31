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

use crate::fifo::Fifo;
use crate::{ndi, receiver_flow_id, receiver_label, state, store, ReceiverState};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wbs_mxl::{engine, media_now, ClockedWriter, MxlFlow};
use wbs_rackio::{lock, peaks_at_rate, MAXIMUM_BLOCK, MAXIMUM_CHANNELS, RING_SECONDS};

/// Gives the MXL flow of receiver `index` (0 … 3) at `channel_count` channels and `rate` hertz. It makes a new flow
/// when the width or the rate changes, and closes the old flow.
///
/// Why: an MXL flow has a fixed width and rate. The receiver's flow must follow the NDI source's audio.
fn receiver_flow(index: usize, channel_count: usize, rate: u32) -> Arc<MxlFlow> {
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
    if let Some(old) = rack.receivers[index].flow.replace(flow.clone()) {
        old.close();
    }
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
fn needs_receiver(source: &str, can_advertise: impl FnOnce() -> bool) -> bool {
    !source.is_empty() || can_advertise()
}

/// Runs receiver `index`: it connects to the NDI source and puts each audio frame into its buffer
/// (fifo.rs). Each 5 milliseconds it writes the due samples from the buffer into the flow, on the TAI (International
/// Atomic Time) clock (silence when the buffer is empty or no source is set).
///
/// Why: the router and the meters read the flow on the clock. The flow must move also without a source, and the
/// network's jitter must not reach the ring (NDI.WBSps.ca#2).
fn worker(index: usize) {
    // The flow is always there for the router: silence at 48 kHz stereo until a source sets its width and rate.
    let (channel_count, rate) = {
        let rack = lock(state());
        let receiver = &rack.receivers[index];
        (receiver.channels.max(2), if receiver.rate == 0 { 48000 } else { receiver.rate })
    };
    let mut flow = receiver_flow(index, channel_count, rate);
    let mut fifo = Fifo::new(flow.channel_count, flow.sample_rate);
    let mut writer = ClockedWriter::default();
    // The slips of the earlier buffers and writers of this thread (a format change makes new ones).
    let mut slips_before = 0u64;
    let mut receiver: Option<ndi::Receiver> = None;
    // The source that the NDI receiver is set to ("": none, or RECEIVE is off).
    let mut joined = String::new();
    // The tally that went upstream on this receiver (None: not sent yet; a new receiver sends again).
    let mut sent: Option<ndi::Tally> = None;
    let mut quiet = Instant::now();
    let mut counted = Instant::now();
    let mut tries = Instant::now() - Duration::from_secs(10);
    loop {
        // A control tool changed the source inside the SDK: take it into SOURCE and RECEIVE.
        let change = receiver.as_ref().and_then(ndi::Receiver::source_change).filter(|name| *name != joined);
        if let Some(name) = &change {
            wbs_log::information("ndi", &format!("NDI RX {}: a control tool set the source to \"{name}\"", index + 1));
            take_source(&mut lock(state()).receivers[index], name);
            // The save waits for the disk, which can take 1 s: this thread must go on writing the flow.
            std::thread::spawn(store::save);
        }
        let wanted = {
            let rack = lock(state());
            let settings = &rack.receivers[index];
            if settings.enable { settings.source.clone() } else { String::new() }
        };
        if wanted != joined || change.is_some() {
            // A control tool's change is already made in the SDK.
            if let Some(connected) = receiver.as_ref().filter(|_| change.as_ref() != Some(&wanted)) {
                connected.connect(&wanted);
            }
            joined = wanted;
            tries = Instant::now() - Duration::from_secs(10);
            // The new source starts with an empty buffer and no slips.
            forget_source(&mut lock(state()).receivers[index]);
            fifo = Fifo::new(flow.channel_count, flow.sample_rate);
            writer = ClockedWriter::default();
            slips_before = 0;
            if !joined.is_empty() {
                wbs_log::information("ndi", &format!("NDI RX {}: receiving NDI \"{joined}\" into {}", index + 1, receiver_flow_id(index + 1)));
            }
        }
        // Each second, and at once after a change: the receiver is made when it is needed and let go when it is not.
        let due = tries.elapsed() >= Duration::from_secs(1);
        if due && receiver.is_some() && !needs_receiver(&joined, ndi::can_advertise) {
            tries = Instant::now();
            receiver = None;
            sent = None;
        }
        if receiver.is_none() && due && needs_receiver(&joined, ndi::can_advertise) {
            tries = Instant::now();
            let failure = match ndi::runtime() {
                Err(load_error) => Some(load_error),
                Ok(_) => match ndi::Receiver::new(&joined, &format!("WBS NDI RX {}", index + 1)) {
                    Some(mut made) => {
                        made.advertise();
                        receiver = Some(made);
                        sent = None;
                        None
                    }
                    None => Some(format!("could not receive \"{joined}\"")),
                },
            };
            // Without a source, a missing receiver is not an error of this slot.
            if !joined.is_empty() {
                lock(state()).receivers[index].error = failure.unwrap_or_default();
            }
        }
        let got = match &receiver {
            Some(connected) => match connected.capture(TICK_MILLISECONDS) {
                Ok(Some(ndi::Frame::Audio(audio))) => Some(audio),
                Ok(Some(ndi::Frame::Meta(xml))) => {
                    // The source's identity comes once on each connect (meta.rs, NDI.WBSps.ca#5).
                    if let Some(identity) = crate::meta::parse(&xml) {
                        lock(state()).receivers[index].sender = Some(identity);
                    }
                    None
                }
                Ok(None) => None,
                Err(ndi::Lost) => {
                    lock(state()).receivers[index].error = format!("\"{joined}\": connection lost");
                    receiver = None;
                    None
                }
            },
            None => {
                // No receiver: only the flow's silence is due, at the pace of a resting mixer.
                std::thread::sleep(wbs_rackio::pace::MIXER_REST);
                None
            }
        };
        if let Some(audio) = got {
            let channel_count = audio.channels.len().min(MAXIMUM_CHANNELS);
            if channel_count != flow.channel_count || audio.rate != flow.sample_rate {
                flow = receiver_flow(index, channel_count, audio.rate);
                slips_before += writer.slips + fifo.underruns + fifo.overruns;
                fifo = Fifo::new(channel_count, audio.rate);
                writer = ClockedWriter::default();
            }
            fifo.push(&audio.channels[..channel_count]);
            let single_precision: Vec<Vec<f32>> =
                audio.channels.iter().take(channel_count).map(|channel| channel.iter().map(|sample| *sample as f32).collect()).collect();
            let waiting = fifo.sample_count() as f64 * 1000.0 / flow.sample_rate as f64;
            let mut rack = lock(state());
            if let Some(measured) = audio_latency(audio.timestamp, SystemTime::now(), waiting) {
                let smoothed = &mut rack.receivers[index].audio_latency_milliseconds;
                *smoothed = Some(smoothed.map_or(measured, |before| before + (measured - before) / 64.0));
            }
            peaks_at_rate(&single_precision, &mut rack.receivers[index].peak, audio.rate);
            rack.receivers[index].last = Some(Instant::now());
            quiet = Instant::now();
        } else if quiet.elapsed() >= Duration::from_millis(20) {
            // No audio came: the held peaks fall.
            quiet = Instant::now();
            let mut rack = lock(state());
            for peak in rack.receivers[index].peak.iter_mut() {
                *peak *= 0.9;
            }
        }
        // The pacing loop: write the samples that are due on the clock, from the buffer.
        let now = media_now(flow.sample_rate);
        let due = writer.due(now, flow.sample_rate).min(MAXIMUM_BLOCK);
        if due >= (flow.sample_rate * TICK_MILLISECONDS / 1000) as usize {
            let channels = fifo.take(due);
            writer.write_at(&flow, now, &channels);
            let mut rack = lock(state());
            rack.receivers[index].slips = slips_before + writer.slips + fifo.underruns + fifo.overruns;
            rack.receivers[index].buffer_milliseconds = (fifo.sample_count() as f64 * 1000.0 / flow.sample_rate as f64).round() as u32;
        }
        if counted.elapsed() >= Duration::from_millis(500) {
            counted = Instant::now();
            let want = lock(state()).receivers[index].tally;
            if let Some(connected) = &receiver {
                // The SDK (Software Development Kit) keeps the tally and sends it again on each connect, so only a
                // change goes out.
                if sent != Some(want) {
                    connected.set_tally(want);
                    sent = Some(want);
                }
            }
            let connections = receiver.as_ref().map_or(0, |connected| connected.connections());
            // Tried again until it succeeds: a runtime or a discovery server can come later.
            let advertised = receiver.as_mut().is_some_and(ndi::Receiver::advertise);
            let mut rack = lock(state());
            rack.receivers[index].connections = connections;
            rack.receivers[index].advertised = advertised;
        }
    }
}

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
