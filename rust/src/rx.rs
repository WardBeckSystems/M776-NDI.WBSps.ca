// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The receivers (NDI RX 1 … 4): each takes one NDI source and writes its audio into the MXL pool as
//! wbs-ndi-rx<n>.
//!
//! Why a separate file: the receiver thread and its flow are one job, apart from the API (lib.rs) and the
//! transmitters (tx.rs). lib.rs calls `run` from `post` and `start`. Each 500 ms the thread sends the receiver's
//! tally upstream (tally.rs sets it: PROGRAM while the flow is routed live).

use crate::fifo::Fifo;
use crate::{ndi, rx_flow_id, rx_label, st};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wbs_mxl::{engine, media_now, ClockedWriter, MxlFlow};
use wbs_rackio::{lock, peaks, MAX_BLOCK, MAX_CHANNELS, RING_S};

/// Gives the MXL flow of receiver `k` (0 … 3) at `ch` channels and `rate` Hz. It makes a new flow when the width
/// or the rate changes, and closes the old flow.
///
/// Why: an MXL flow has a fixed width and rate. The receiver's flow must follow the NDI source's audio.
fn rx_flow(k: usize, ch: usize, rate: u32) -> Arc<MxlFlow> {
    {
        let g = lock(st());
        if let Some(f) = &g.rx[k].flow {
            if f.channel_count == ch && f.sample_rate == rate {
                return f.clone();
            }
        }
    }
    let e = engine();
    let f = Arc::new(MxlFlow::new(&e.shm_base_dir(), &e.domain_id(), &rx_flow_id(k + 1), &rx_label(k + 1), rate, ch, rate as usize * RING_S, 256, "rack"));
    wbs_mxl::register_flow(f.clone());
    let mut g = lock(st());
    if let Some(old) = g.rx[k].flow.replace(f.clone()) {
        old.close();
    }
    g.rx[k].channels = ch;
    g.rx[k].rate = rate;
    f
}

/// Stops the thread of receiver `k` (0 … 3) and starts a new one.
///
/// Why: a change of RECEIVE or SOURCE needs a new NDI receiver. The thread runs also when the receiver is off,
/// because it writes silence into the flow.
pub(crate) fn run(k: usize) {
    let stop = Arc::new(AtomicBool::new(false));
    let old = lock(st()).rx[k].stop.replace(stop.clone());
    if let Some(s) = old {
        s.store(true, Ordering::Release);
    }
    {
        let mut g = lock(st());
        let r = &mut g.rx[k];
        r.last = None;
        r.connections = 0;
        r.peak.clear();
        r.error.clear();
        r.slips = 0;
        r.buffer_ms = 0;
        r.sender = None;
    }
    std::thread::Builder::new().name(format!("ndi-rx-{}", k + 1)).spawn(move || worker(k, &stop)).ok();
}

/// The pacing step: the loop writes when at least 5 ms of samples are due.
///
/// Why: the ring moves in small even steps on the clock; the NDI capture waits at most this long for a frame.
const TICK_MS: u32 = 5;

/// Runs receiver `k` until `stop` is set: it connects to the NDI source and puts each audio frame into its buffer
/// (fifo.rs). Each 5 ms it writes the due samples from the buffer into the flow, on the TAI clock (silence when the
/// buffer is empty or no source is set).
///
/// Why: the router and the meters read the flow on the clock. The flow must move also without a source, and the
/// network's jitter must not reach the ring (NDI.WBSps.ca#2).
fn worker(k: usize, stop: &AtomicBool) {
    let (enable, source) = { let g = lock(st()); (g.rx[k].enable, g.rx[k].source.clone()) };
    // The flow is always there for the router: silence at 48 kHz stereo until a source sets its width and rate.
    let (ch, rate) = { let g = lock(st()); (g.rx[k].channels.max(2), if g.rx[k].rate == 0 { 48000 } else { g.rx[k].rate }) };
    let mut flow = rx_flow(k, ch, rate);
    let mut fifo = Fifo::new(flow.channel_count, flow.sample_rate);
    let mut writer = ClockedWriter::default();
    // The slips of the earlier buffers and writers of this thread (a format change makes new ones).
    let mut slips_before = 0u64;
    let mut recv: Option<ndi::Receiver> = None;
    // The tally that went upstream on this receiver (None: not sent yet; a new receiver sends again).
    let mut sent: Option<ndi::Tally> = None;
    let mut quiet = Instant::now();
    let mut counted = Instant::now();
    let mut tries = Instant::now() - Duration::from_secs(10);
    while !stop.load(Ordering::Acquire) {
        if enable && !source.is_empty() && recv.is_none() && tries.elapsed() >= Duration::from_secs(1) {
            tries = Instant::now();
            match ndi::lib() {
                Err(e) => lock(st()).rx[k].error = e.to_string(),
                Ok(_) => match ndi::Receiver::new(&source, &format!("WBS NDI RX {}", k + 1)) {
                    Some(x) => {
                        wbs_log::info("ndi", &format!("NDI RX {}: receiving NDI \"{source}\" into {}", k + 1, rx_flow_id(k + 1)));
                        {
                            let mut g = lock(st());
                            g.rx[k].error.clear();
                            g.rx[k].sender = None;
                        }
                        recv = Some(x);
                        sent = None;
                    }
                    None => lock(st()).rx[k].error = format!("could not receive \"{source}\""),
                },
            }
        }
        let got = match &recv {
            Some(x) => match x.capture(TICK_MS) {
                Ok(Some(ndi::Frame::Audio(a))) => Some(a),
                Ok(Some(ndi::Frame::Meta(xml))) => {
                    // The source's identity comes once on each connect (meta.rs, NDI.WBSps.ca#5).
                    if let Some(id) = crate::meta::parse(&xml) {
                        lock(st()).rx[k].sender = Some(id);
                    }
                    None
                }
                Ok(None) => None,
                Err(ndi::Lost) => {
                    lock(st()).rx[k].error = format!("\"{source}\": connection lost");
                    recv = None;
                    None
                }
            },
            None => {
                std::thread::sleep(Duration::from_millis(TICK_MS as u64));
                None
            }
        };
        if let Some(a) = got {
            let ch = a.chans.len().min(MAX_CHANNELS);
            if ch != flow.channel_count || a.rate != flow.sample_rate {
                flow = rx_flow(k, ch, a.rate);
                slips_before += writer.slips + fifo.underruns + fifo.overruns;
                fifo = Fifo::new(ch, a.rate);
                writer = ClockedWriter::default();
            }
            fifo.push(&a.chans[..ch]);
            let f: Vec<Vec<f32>> = a.chans.iter().take(ch).map(|c| c.iter().map(|v| *v as f32).collect()).collect();
            let mut g = lock(st());
            peaks(&f, &mut g.rx[k].peak);
            g.rx[k].last = Some(Instant::now());
            quiet = Instant::now();
        } else if quiet.elapsed() >= Duration::from_millis(20) {
            // No audio came: the held peaks fall.
            quiet = Instant::now();
            let mut g = lock(st());
            for p in g.rx[k].peak.iter_mut() {
                *p *= 0.9;
            }
        }
        // The pacing loop: write the samples that are due on the clock, from the buffer.
        let now = media_now(flow.sample_rate);
        let n = writer.due(now, flow.sample_rate).min(MAX_BLOCK);
        if n >= (flow.sample_rate * TICK_MS / 1000) as usize {
            let chans = fifo.take(n);
            writer.write_at(&flow, now, &chans);
            let mut g = lock(st());
            g.rx[k].slips = slips_before + writer.slips + fifo.underruns + fifo.overruns;
            g.rx[k].buffer_ms = (fifo.len() as f64 * 1000.0 / flow.sample_rate as f64).round() as u32;
        }
        if counted.elapsed() >= Duration::from_millis(500) {
            counted = Instant::now();
            let want = lock(st()).rx[k].tally;
            if let Some(x) = &recv {
                // The SDK keeps the tally and sends it again on each connect, so only a change goes out.
                if sent != Some(want) {
                    x.set_tally(want);
                    sent = Some(want);
                }
            }
            lock(st()).rx[k].connections = recv.as_ref().map_or(0, |x| x.connections());
        }
    }
}
