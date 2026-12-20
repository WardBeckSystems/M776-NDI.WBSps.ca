// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The receivers (`NDI RX 1 … 4`): each takes one NDI (Network Device Interface) source and writes its audio into the
//! MXL (Media eXchange Layer) pool as wbs-ndi-rx<n>.
//!
//! Why a separate file: the receiver thread and its flow are one job, apart from the API (Application Programming
//! Interface, lib.rs) and the transmitters (transmitters.rs). lib.rs calls `run` from `post` and `start`. Each 500 milliseconds
//! the thread sends the receiver's tally upstream (tally.rs sets it: PROGRAM while the flow is routed live).

use crate::fifo::Fifo;
use crate::{ndi, receiver_flow_id, receiver_label, state};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wbs_mxl::{engine, media_now, ClockedWriter, MxlFlow};
use wbs_rackio::{lock, peaks, MAX_BLOCK, MAX_CHANNELS, RING_S};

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
        &mxl_engine.shm_base_dir(),
        &mxl_engine.domain_id(),
        &receiver_flow_id(index + 1),
        &receiver_label(index + 1),
        rate,
        channel_count,
        rate as usize * RING_S,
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

/// Stops the thread of receiver `index` (0 … 3) and starts a new one.
///
/// Why: a change of RECEIVE or SOURCE needs a new NDI receiver. The thread runs also when the receiver is off,
/// because it writes silence into the flow.
pub(crate) fn run(index: usize) {
    let stop = Arc::new(AtomicBool::new(false));
    let old = lock(state()).receivers[index].stop.replace(stop.clone());
    if let Some(old_stop) = old {
        old_stop.store(true, Ordering::Release);
    }
    {
        let mut rack = lock(state());
        let receiver = &mut rack.receivers[index];
        receiver.last = None;
        receiver.connections = 0;
        receiver.peak.clear();
        receiver.error.clear();
        receiver.slips = 0;
        receiver.buffer_milliseconds = 0;
        receiver.sender = None;
    }
    std::thread::Builder::new().name(format!("ndi-rx-{}", index + 1)).spawn(move || worker(index, &stop)).ok();
}

/// The pacing step: the loop writes when at least 5 milliseconds of samples are due.
///
/// Why: the ring moves in small even steps on the clock; the NDI capture waits at most this long for a frame.
const TICK_MILLISECONDS: u32 = 5;

/// Runs receiver `index` until `stop` is set: it connects to the NDI source and puts each audio frame into its buffer
/// (fifo.rs). Each 5 milliseconds it writes the due samples from the buffer into the flow, on the TAI (International
/// Atomic Time) clock (silence when the buffer is empty or no source is set).
///
/// Why: the router and the meters read the flow on the clock. The flow must move also without a source, and the
/// network's jitter must not reach the ring (NDI.WBSps.ca#2).
fn worker(index: usize, stop: &AtomicBool) {
    let (enable, source) = {
        let rack = lock(state());
        (rack.receivers[index].enable, rack.receivers[index].source.clone())
    };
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
    // The tally that went upstream on this receiver (None: not sent yet; a new receiver sends again).
    let mut sent: Option<ndi::Tally> = None;
    let mut quiet = Instant::now();
    let mut counted = Instant::now();
    let mut tries = Instant::now() - Duration::from_secs(10);
    while !stop.load(Ordering::Acquire) {
        if enable && !source.is_empty() && receiver.is_none() && tries.elapsed() >= Duration::from_secs(1) {
            tries = Instant::now();
            match ndi::runtime() {
                Err(load_error) => lock(state()).receivers[index].error = load_error.to_string(),
                Ok(_) => match ndi::Receiver::new(&source, &format!("WBS NDI RX {}", index + 1)) {
                    Some(made) => {
                        wbs_log::info("ndi", &format!("NDI RX {}: receiving NDI \"{source}\" into {}", index + 1, receiver_flow_id(index + 1)));
                        {
                            let mut rack = lock(state());
                            rack.receivers[index].error.clear();
                            rack.receivers[index].sender = None;
                        }
                        receiver = Some(made);
                        sent = None;
                    }
                    None => lock(state()).receivers[index].error = format!("could not receive \"{source}\""),
                },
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
                    lock(state()).receivers[index].error = format!("\"{source}\": connection lost");
                    receiver = None;
                    None
                }
            },
            None => {
                std::thread::sleep(Duration::from_millis(TICK_MILLISECONDS as u64));
                None
            }
        };
        if let Some(audio) = got {
            let channel_count = audio.channels.len().min(MAX_CHANNELS);
            if channel_count != flow.channel_count || audio.rate != flow.sample_rate {
                flow = receiver_flow(index, channel_count, audio.rate);
                slips_before += writer.slips + fifo.underruns + fifo.overruns;
                fifo = Fifo::new(channel_count, audio.rate);
                writer = ClockedWriter::default();
            }
            fifo.push(&audio.channels[..channel_count]);
            let single_precision: Vec<Vec<f32>> =
                audio.channels.iter().take(channel_count).map(|channel| channel.iter().map(|sample| *sample as f32).collect()).collect();
            let mut rack = lock(state());
            peaks(&single_precision, &mut rack.receivers[index].peak);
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
        let due = writer.due(now, flow.sample_rate).min(MAX_BLOCK);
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
            lock(state()).receivers[index].connections = receiver.as_ref().map_or(0, |connected| connected.connections());
        }
    }
}
