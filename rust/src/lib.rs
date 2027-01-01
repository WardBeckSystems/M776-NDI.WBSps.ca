// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! NDI (Network Device Interface) audio in and out of the MXL (Media eXchange Layer) pool. NDI® is a registered
//! trademark of Vizrt NDI AB. The XTM (Ward-Beck XTM console) shows it as the MOIP (Media over Internet Protocol) → NDI
//! rack.
//!
//! Why: the user asked for NDI in the MOIP (user, 2026-12-12: "in the MOIP i would like to use the NDI SDK to
//! transmit and recieve NDI"). This crate uses the NDI SDK's (Software Development Kit's) runtime. The Tap loads the
//! runtime when it starts (ndi.rs), and tries again each 30 seconds while it is not installed. When the runtime is not
//! installed, the rack shows that, and nothing else changes.
//!
//! This file holds the rack's state, its API (Application Programming Interface) and its start. Other files:
//! - transmitters.rs: the transmitters (on the face `NDI TX 1 … 4`).
//! - receivers.rs: the receivers (on the face `NDI RX 1 … 4`); fifo.rs: a receiver's buffer, which takes the network's jitter.
//! - store.rs: the settings in ndi.json.
//! - ndi.rs: the binding to the NDI runtime; retry.rs: its load, which tries again after a failure.
//! - video.rs: the video of the receivers, taken by an outside gateway that this rack controls.
//! - meta.rs: the identity metadata of each sender (IS-04 device id, web control link) and its parse.
//! - tally.rs: the NDI tallies: `tx[n].tally`, the IS-07 tallies ndi/tx<n>/program and /preview, program/<flow>, and
//!   the tally that each receiver sends upstream while its flow is routed live.
//! - plugin.rs: the plugin that connects the crate to the Tap host.
//!
//! The modules:
//! - `NDI TX 1 … 4`: each transmitter sends one MXL flow (any width, at its rate) as an NDI audio source. The source
//!   name is "<THIS MACHINE> (<NAME>)". SEND is on or off. The Tap refuses SEND while the install profile allows
//!   no transmitter.
//! - `NDI RX 1 … 4`: each receiver takes one NDI source (audio only, it never asks for video). It writes the audio
//!   into the MXL pool as `wbs-ndi-rx<n>` (`"NDI RX n"`), as wide as the source and at its rate. The flow is always
//!   there (silence while no audio comes), so that the router and the receivers can patch it. With VIDEO on, an
//!   outside gateway takes the video of the same source into its own MXL video flow (video.rs).
//!
//! API:
//! - GET  /api/ndi: `{runtime: {loaded, version, path, error}, sources: [{name, url}], tx: [...], rx: [...], refused}`
//!   (`tx[n].tally {program, preview}`: what the transmitter's receivers say; `rx[n].tally`: what the receiver sends
//!   up; `rx[n].sender {device_id, tx}`: the Ward-Beck identity of the source, null for a sender of another maker;
//!   `rx[n].advertised`: NDI control tools can see and connect the receiver)
//!   `rx[n].test`: the receiver is under a held TEST and sends PROGRAM (XTM issue 449)
//! - POST /api/ndi: {"test": {"rx": 1, "on": true, "holder": "window-7c1f"}}: a held TEST. The page repeats it each
//!   second; without a repeat it ends after 3 seconds (10 seconds with no holder).
//! - POST /api/ndi: {"tx": {"n": 1, "enable": true, "src": "<flow id>", "name": "WBS NDI 1"}}
//! - POST /api/ndi: {"rx": {"n": 1, "enable": true, "source": "<NDI source name>", "video": true}}
//! - POST /api/ndi: {"video_gateway": "http://127.0.0.1:8240"} ("": no gateway). GET gives it as
//!   `video_gateway {url, error}`, and each receiver's video as `rx[n].video {enable, present, flow, width, height,
//!   delay_milliseconds, error}`.
//!
//! The Tap keeps the settings in ndi.json beside the log.

mod clerk;
mod fifo;
mod meta;
pub mod ndi;
mod plugin;
mod retry;
mod receivers;
mod store;
mod tally;
mod transmitters;
mod video;
pub use plugin::plug;

use serde_json::{json, Map, Value};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_mxl::MxlFlow;
use wbs_rackio::lock;

/// The number of transmitters, and the number of receivers, in the rack.
///
/// Why: the rack has four of each. The API, the parameters and the face all count to this number.
pub const SLOTS: usize = 4;

/// Gives the MXL flow id of receiver `number` (1 … 4): "wbs-ndi-rx<n>".
///
/// Why: the router, the signal path and the devices list find a receiver's audio by this id.
pub fn receiver_flow_id(number: usize) -> String {
    format!("wbs-ndi-rx{number}")
}

/// Gives the label of receiver `number`'s flow: "NDI RX <n>".
///
/// Why: the router and the meters show this label for the flow.
fn receiver_label(number: usize) -> String {
    format!("NDI RX {number}")
}

/// Gives the default NDI name of transmitter `number`: "WBS NDI <n>".
///
/// Why: a transmitter must have a name on the network. The Tap uses this name when the user gives none.
fn default_transmitter_name(number: usize) -> String {
    format!("WBS NDI {number}")
}

/// The settings and the live state of one transmitter.
///
/// Why: the API, the face and the transmitter thread share this state through the rack's mutex.
#[derive(Default, Clone)]
struct TransmitterState {
    enable: bool,
    /// The MXL flow that the transmitter sends ("src" in the API).
    flow: String,
    name: String,
    flow_label: String,
    channels: usize,
    rate: u32,
    connections: i32,
    peak: Vec<f32>,
    error: String,
    /// The tally that the transmitter's NDI receivers send (tally.rs).
    tally: ndi::Tally,
    /// `tally` went out to the tally store at least once (tally.rs publishes only a change).
    tally_set: bool,
    /// Tells the running thread to stop. Each start replaces it.
    stop: Option<Arc<AtomicBool>>,
}

/// The settings and the live state of one receiver.
///
/// Why: the API, the face and the receiver thread share this state through the rack's mutex.
#[derive(Default, Clone)]
struct ReceiverState {
    enable: bool,
    source: String,
    channels: usize,
    rate: u32,
    connections: i32,
    /// The time of the last audio frame. The API gives its age as `age_s`.
    last: Option<Instant>,
    flow: Option<Arc<MxlFlow>>,
    peak: Vec<f32>,
    /// The slips since the receiver started: the buffer went empty or too full, or the writer went back to "now".
    slips: u64,
    /// The audio in the receiver's buffer, in milliseconds.
    buffer_milliseconds: u32,
    error: String,
    /// The tally that the receiver sends upstream: PROGRAM while its flow is routed live (tally.rs).
    tally: ndi::Tally,
    /// The Ward-Beck identity in the source's connection metadata (meta.rs). None: not got yet, or another maker.
    sender: Option<meta::SenderId>,
    /// The receiver is listed on the NDI Discovery Server, where control tools can connect it.
    advertised: bool,
    /// The time from the sender's timestamp until the audio is written, smoothed (None: not measured). video.rs
    /// aligns the video with it.
    audio_latency_milliseconds: Option<f64>,
    /// The video of the source, taken by the outside gateway (video.rs).
    video: video::Video,
}

/// The whole rack: the transmitters, the receivers and the NDI sources that the finder hears.
///
/// Why: one mutex holds all the rack's state, so that the API reads one consistent picture.
#[derive(Clone)]
struct State {
    transmitters: Vec<TransmitterState>,
    receivers: Vec<ReceiverState>,
    /// (name, address) of each NDI source, sorted by name.
    sources: Vec<(String, String)>,
    /// The address of the outside video gateway ("": none) and why the last pass to it failed ("": it did not).
    video_gateway: String,
    video_gateway_error: String,
}

/// Gives the rack's state. The first call makes it.
///
/// Why: the API, the threads and the store use the same state. A static makes it available to all of them.
fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(State {
            transmitters: (1..=SLOTS).map(|number| TransmitterState { name: default_transmitter_name(number), ..Default::default() }).collect(),
            receivers: (1..=SLOTS).map(|_| ReceiverState::default()).collect(),
            sources: Vec::new(),
            video_gateway: video::DEFAULT_GATEWAY.to_string(),
            video_gateway_error: String::new(),
        })
    })
}

/// Changes peak values (linear, 1.0 = 0 dBFS) into dBFS with one decimal. A value below 1e-6 gives −120.
///
/// Why: the face's meters take dBFS.
fn decibels_full_scale(peaks: &[f32]) -> Vec<f64> {
    peaks.iter().map(|peak| if *peak > 1e-6 { (20.0 * (*peak as f64).log10() * 10.0).round() / 10.0 } else { -120.0 }).collect()
}

/// Gives the state of the NDI runtime as JSON (JavaScript Object Notation): {loaded, version, path, error}.
///
/// Why: the face shows NO NDI and the reason when the runtime is not loaded.
fn runtime() -> Value {
    // Force a try when the runtime is not loaded, so that a runtime installed while the Tap runs shows at once.
    match ndi::load(true) {
        Ok(loaded) => json!({"loaded": true, "version": loaded.version(), "path": loaded.path, "error": ""}),
        Err(load_error) => json!({"loaded": false, "version": "", "path": "", "error": load_error}),
    }
}

/// Gives the whole rack as JSON (the reply to GET /api/ndi).
///
/// Why: the face, the plugin's signal path and the parameters read all their values from this reply.
pub fn status() -> Value {
    // The audio threads wait for this lock: it is held for a copy only. `runtime` below can look for the library on the disk.
    let rack = lock(state()).clone();
    let refused = wbs_common::profile::refuse_transmit();
    let transmitters: Vec<Value> = rack.transmitters.iter().enumerate().map(|(index, transmitter)| json!({
        "n": index + 1, "enable": transmitter.enable, "name": transmitter.name, "src": transmitter.flow, "src_label": transmitter.flow_label,
        "channels": transmitter.channels, "rate": transmitter.rate, "connections": transmitter.connections, "dbfs": decibels_full_scale(&transmitter.peak), "tally": tally::json(transmitter.tally),
        "sending": transmitter.enable && refused.is_none() && transmitter.error.is_empty() && transmitter.channels > 0,
        "error": refused.clone().filter(|_| transmitter.enable).unwrap_or_else(|| transmitter.error.clone()),
    })).collect();
    let receivers: Vec<Value> = rack.receivers.iter().enumerate().map(|(index, receiver)| {
        let age = receiver.last.map(|last| (last.elapsed().as_secs_f64() * 10.0).round() / 10.0).unwrap_or(-1.0);
        json!({
            "n": index + 1, "enable": receiver.enable, "source": receiver.source, "flow": receiver_flow_id(index + 1),
            "label": receiver_label(index + 1), "channels": receiver.channels, "rate": receiver.rate, "connections": receiver.connections, "age_s": age,
            "slips": receiver.slips, "buffer_ms": receiver.buffer_milliseconds, "receiving": receiver.enable && (0.0..1.0).contains(&age), "dbfs": decibels_full_scale(&receiver.peak), "error": receiver.error, "tally": tally::json(receiver.tally), "test": tally::tested(index + 1),
            "advertised": receiver.advertised,
            "video": receiver.video.json(),
            "sender": receiver.sender.as_ref().map(|sender| json!({"device_id": sender.device_id, "tx": sender.transmitter})),
        })
    }).collect();
    let sources: Vec<Value> = rack.sources.iter().map(|(name, address)| json!({"name": name, "url": address})).collect();
    json!({"runtime": runtime(), "sources": sources, "tx": transmitters, "rx": receivers, "refused": refused, "video_gateway": {"url": rack.video_gateway, "error": rack.video_gateway_error}})
}

/// Gives each transmitter and each receiver as a device (for GET /api/plugins).
///
/// Why: the host lists every device of every plugin, with the flows that it reads and writes.
pub fn devices() -> Vec<wbs_plugin::Device> {
    let rack = lock(state());
    let mut devices: Vec<wbs_plugin::Device> = rack.transmitters.iter().enumerate().map(|(index, transmitter)| wbs_plugin::Device {
        id: format!("ntx-{}", index + 1),
        label: format!("NDI TX {} {}", index + 1, transmitter.name),
        kind: "ndi-sender".into(),
        on: transmitter.enable,
        writes: vec![],
        reads: (!transmitter.flow.is_empty()).then(|| transmitter.flow.clone()).into_iter().collect(),
        endpoints: vec!["/api/ndi".into()],
        // `input_places`: one input place, listed also while nothing is connected (XTM (Ward-Beck XTM console) issue 260)
        extra: json!({"input_places": 1, "name": transmitter.name, "connections": transmitter.connections}),
    }).collect();
    devices.extend(rack.receivers.iter().enumerate().map(|(index, receiver)| wbs_plugin::Device {
        id: format!("nrx-{}", index + 1),
        label: format!("NDI RX {}", index + 1),
        kind: "ndi-receiver".into(),
        on: receiver.enable,
        writes: vec![receiver_flow_id(index + 1)],
        reads: vec![],
        endpoints: vec!["/api/ndi".into()],
        extra: json!({"source": receiver.source, "channels": receiver.channels, "rate": receiver.rate}),
    }));
    devices
}

/// Reads the slot number `n` (1 … 4) of a POST and gives its index (0 … 3).
///
/// Why: each POST names one transmitter or one receiver. A wrong number gives an error, not a panic.
fn slot(body: &Map<String, Value>) -> Result<usize, String> {
    let number = body.get("n").and_then(Value::as_u64).ok_or("n: 1 … 4")? as usize;
    if (1..=SLOTS).contains(&number) { Ok(number - 1) } else { Err(format!("n: 1 … {SLOTS}")) }
}

/// Tells if this POST turns a transmitter on.
///
/// Why: the plugin refuses such a POST while the install profile allows no transmitter.
pub fn would_start(body: &Map<String, Value>) -> bool {
    body.get("tx").and_then(Value::as_object).and_then(|transmitter| transmitter.get("enable")).and_then(Value::as_bool) == Some(true)
}

/// Applies one POST /api/ndi, saves the settings and gives the rack (as `status`).
///
/// Why: this is the only path by which the API changes a transmitter or a receiver (a control tool changes a
/// receiver's source in receivers.rs). It starts a transmitter's thread again only when a setting that the thread
/// uses changes.
pub fn post(body: &Map<String, Value>) -> Result<Value, String> {
    if let Some(test) = body.get("test").and_then(Value::as_object) {
        // a held TEST of one receiver: {"test": {"rx": 1, "on": true, "holder": "window-7c1f"}} (XTM issue 449)
        let number = test.get("rx").and_then(Value::as_u64).filter(|number| (1..=SLOTS as u64).contains(number)).ok_or(format!("test: rx is 1 … {SLOTS}"))? as usize;
        let on = test.get("on").and_then(Value::as_bool).ok_or("test: on is true or false")?;
        let holder = test.get("holder").and_then(Value::as_str).unwrap_or(wbs_tally::holds::NOBODY);
        if holder.len() > 64 {
            return Err("test: holder has at most 64 characters".into());
        }
        tally::hold_test(number, holder, on);
    }
    if let Some(value) = body.get("video_gateway") {
        let address = video::gateway_address(value.as_str().ok_or("video_gateway must be text")?)?;
        lock(state()).video_gateway = address;
    }
    if let Some(settings) = body.get("tx").and_then(Value::as_object) {
        let index = slot(settings)?;
        if let Some(receiver_flow) = settings.get("src").and_then(Value::as_str).and_then(|flow| feeds_back(index, flow)) {
            return Err(format!("NDI TX {} cannot send {receiver_flow}: an NDI RX takes this transmitter back into it (it would feed back)", index + 1));
        }
        let mut restart = false;
        {
            let mut rack = lock(state());
            let transmitter = &mut rack.transmitters[index];
            if let Some(value) = settings.get("enable") {
                transmitter.enable = value.as_bool().ok_or("enable must be true or false")?;
                restart = true;
            }
            if let Some(value) = settings.get("src") {
                let flow = value.as_str().ok_or("src must be a flow id")?.to_string();
                restart |= flow != transmitter.flow;
                transmitter.flow = flow;
                transmitter.flow_label.clear();
            }
            if let Some(value) = settings.get("name") {
                let name = value.as_str().ok_or("name must be text")?.trim().to_string();
                let name = if name.is_empty() { default_transmitter_name(index + 1) } else { name.chars().take(32).collect() };
                restart |= name != transmitter.name;
                transmitter.name = name;
            }
        }
        if restart {
            transmitters::run(index);
        }
    }
    if let Some(settings) = body.get("rx").and_then(Value::as_object) {
        let index = slot(settings)?;
        let mut rack = lock(state());
        let receiver = &mut rack.receivers[index];
        // The receiver's thread (receivers.rs) sees the change and connects.
        if let Some(value) = settings.get("enable") {
            let enable = value.as_bool().ok_or("enable must be true or false")?;
            if enable != receiver.enable {
                receiver.enable = enable;
                receivers::forget_source(receiver);
            }
        }
        if let Some(value) = settings.get("source") {
            let source = value.as_str().ok_or("source must be an NDI source name")?.to_string();
            if source != receiver.source {
                receiver.source = source;
                receivers::forget_source(receiver);
            }
        }
        if let Some(value) = settings.get("video") {
            receiver.video.enable = value.as_bool().ok_or("video must be true or false")?;
        }
    }
    store::save();
    Ok(status())
}

/// Gives the receiver flow (wbs-ndi-rx<m>) through which flow `flow` would feed transmitter `transmitter_index` (0 … 3)
/// back to itself, or None. That is a receiver on the path of `flow` whose NDI source is transmitter
/// `transmitter_index` of this Tap.
///
/// Why: COMS.WBSps.ca#2. A receiver that takes our own transmitter makes a loop when the transmitter sends a flow
/// that the receiver feeds. The path walk (wbs_plugin::path) finds the receivers on the path of `flow`. Call it
/// without the state lock: the walk reads the status of each application.
fn feeds_back(transmitter_index: usize, flow: &str) -> Option<String> {
    let rack = status();
    wbs_plugin::path::upstream(flow).into_iter().find(|upstream_flow| {
        let Some(receiver_index) = upstream_flow.strip_prefix("wbs-ndi-rx").and_then(|number| number.parse::<usize>().ok()).and_then(|number| number.checked_sub(1)) else {
            return false;
        };
        plugin::receiver_own_transmitter(&rack, receiver_index) == Some(transmitter_index)
    })
}

/// Starts one finder thread. Each second, it puts the NDI sources that it hears into the rack's state.
///
/// Why: the face's SOURCE list shows these sources. One finder serves all four receivers. While the runtime is
/// not loaded, the thread waits and tries again each 5 seconds (ndi::runtime itself tries to load each 30 seconds), so
/// that the
/// finder starts when the runtime is installed while the Tap runs.
fn run_finder() {
    std::thread::Builder::new().name("ndi-find".into()).spawn(|| {
        let finder = loop {
            if let Some(finder) = ndi::Finder::new() {
                break finder;
            }
            std::thread::sleep(Duration::from_secs(5));
        };
        loop {
            let mut sources = finder.sources();
            sources.sort();
            lock(state()).sources = sources;
            std::thread::sleep(Duration::from_secs(1));
        }
    }).ok();
}

/// Starts the rack as it was saved. The receivers' flows are always there. The transmitters and receivers that
/// were on start again.
///
/// Why: the Tap calls this once at start, so that the rack comes back after a restart.
pub fn start() {
    store::load();
    if let Err(load_error) = ndi::runtime() {
        wbs_log::information("ndi", &load_error);
    }
    run_finder();
    tally::publish_all();
    tally::run();
    video::run();
    for index in 0..SLOTS {
        transmitters::run(index);
        receivers::run(index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that the devices list has four transmitters, then four receivers, and the receivers' flows.
    #[test]
    fn devices_four_senders_four_receivers() {
        let listed = devices();
        let ids: Vec<&str> = listed.iter().map(|device| device.id.as_str()).collect();
        assert_eq!(ids, ["ntx-1", "ntx-2", "ntx-3", "ntx-4", "nrx-1", "nrx-2", "nrx-3", "nrx-4"]);
        assert_eq!(listed[4].writes, ["wbs-ndi-rx1"]);
    }

    /// Checks the loop guard (COMS.WBSps.ca#2): receiver 2 takes our own transmitter 3, a fake application makes
    /// "ndi-test-out" from wbs-ndi-rx2. Transmitter 3 cannot send ndi-test-out; transmitter 1 can, and transmitter 3
    /// can send another flow.
    #[test]
    fn a_transmitter_cannot_send_its_own_receiver() {
        wbs_plugin::path::provide(plugin::hop);
        wbs_plugin::path::provide(|flow| (flow == "ndi-test-out").then(|| wbs_plugin::path::Hop::new().flow("wbs-ndi-rx2")));
        {
            let mut rack = lock(state());
            let name = rack.transmitters[2].name.clone();
            rack.receivers[1].source = format!("{} ({name})", wbs_sdp::host_name().to_ascii_uppercase());
        }
        assert_eq!(feeds_back(2, "ndi-test-out").as_deref(), Some("wbs-ndi-rx2"));
        assert_eq!(feeds_back(0, "ndi-test-out"), None);
        assert_eq!(feeds_back(2, "ndi-test-other"), None);
        lock(state()).receivers[1].source.clear();
    }

    /// Checks that a POST must name a slot from 1 to 4, and that `would_start` finds a transmitter that turns on.
    #[test]
    fn a_post_names_its_slot() {
        let bad: Map<String, Value> = serde_json::from_str(r#"{"n": 5}"#).unwrap();
        assert!(slot(&bad).is_err());
        let ok: Map<String, Value> = serde_json::from_str(r#"{"n": 4}"#).unwrap();
        assert_eq!(slot(&ok), Ok(3));
        let start: Map<String, Value> = serde_json::from_str(r#"{"tx": {"n": 1, "enable": true}}"#).unwrap();
        assert!(would_start(&start));
    }
}
