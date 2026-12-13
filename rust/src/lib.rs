// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! NDI® audio in and out of the MXL pool. The XTM shows it as the MOIP → NDI rack.
//!
//! Why: the user asked for NDI in the MOIP (user, 2026-12-12: "in the MOIP i would like to use the NDI SDK to
//! transmit and recieve NDI"). This crate uses the NDI SDK's runtime. The Tap loads the runtime when it starts
//! (ndi.rs), and tries again each 30 s while it is not installed. When the runtime is not installed, the rack shows
//! that, and nothing else changes.
//!
//! This file holds the rack's state, its API and its start. Other files:
//! - tx.rs: the transmitters (NDI TX 1 … 4).
//! - rx.rs: the receivers (NDI RX 1 … 4); fifo.rs: a receiver's buffer, which takes the network's jitter.
//! - store.rs: the settings in ndi.json.
//! - ndi.rs: the binding to the NDI runtime; retry.rs: its load, which tries again after a failure.
//! - meta.rs: the identity metadata of each sender (IS-04 device id, web control link) and its parse.
//! - tally.rs: the NDI tallies: tx[n].tally, the IS-07 tallies ndi/tx<n>/program and /preview, program/<flow>, and
//!   the tally that each receiver sends upstream while its flow is routed live.
//! - plugin.rs: the plugin that connects the crate to the Tap host.
//!
//! The modules:
//! - NDI TX 1 … 4: each transmitter sends one MXL flow (any width, at its rate) as an NDI audio source. The source
//!   name is "<THIS MACHINE> (<NAME>)". SEND is on or off. The Tap refuses SEND while the install profile allows
//!   no transmitter.
//! - NDI RX 1 … 4: each receiver takes one NDI source (audio only, it never asks for video). It writes the audio
//!   into the MXL pool as wbs-ndi-rx<n> ("NDI RX n"), as wide as the source and at its rate. The flow is always
//!   there (silence while no audio comes), so that the router and the receivers can patch it.
//!
//! API:
//! - GET  /api/ndi: {runtime: {loaded, version, path, error}, sources: [{name, url}], tx: [...], rx: [...], refused}
//!   (tx[n].tally {program, preview}: what the transmitter's receivers say; rx[n].tally: what the receiver sends up;
//!   rx[n].sender {device_id, tx}: the Ward-Beck identity of the source, null for a sender of another maker)
//! - POST /api/ndi: {"tx": {"n": 1, "enable": true, "src": "<flow id>", "name": "WBS NDI 1"}}
//! - POST /api/ndi: {"rx": {"n": 1, "enable": true, "source": "<NDI source name>"}}
//!
//! The Tap keeps the settings in ndi.json beside the log.

mod fifo;
mod meta;
pub mod ndi;
mod plugin;
mod retry;
mod rx;
mod store;
mod tally;
mod tx;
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

/// Gives the MXL flow id of receiver `n` (1 … 4): "wbs-ndi-rx<n>".
///
/// Why: the router, the signal path and the devices list find a receiver's audio by this id.
pub fn rx_flow_id(n: usize) -> String {
    format!("wbs-ndi-rx{n}")
}

/// Gives the label of receiver `n`'s flow: "NDI RX <n>".
///
/// Why: the router and the meters show this label for the flow.
fn rx_label(n: usize) -> String {
    format!("NDI RX {n}")
}

/// Gives the default NDI name of transmitter `n`: "WBS NDI <n>".
///
/// Why: a transmitter must have a name on the network. The Tap uses this name when the user gives none.
fn default_tx_name(n: usize) -> String {
    format!("WBS NDI {n}")
}

/// The settings and the live state of one transmitter.
///
/// Why: the API, the face and the transmitter thread share this state through the rack's mutex.
#[derive(Default)]
struct Tx {
    enable: bool,
    src: String,
    name: String,
    src_label: String,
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
#[derive(Default)]
struct Rx {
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
    /// The audio in the receiver's buffer, in ms.
    buffer_ms: u32,
    error: String,
    /// The tally that the receiver sends upstream: PROGRAM while its flow is routed live (tally.rs).
    tally: ndi::Tally,
    /// The Ward-Beck identity in the source's connection metadata (meta.rs). None: not got yet, or another maker.
    sender: Option<meta::SenderId>,
    /// Tells the running thread to stop. Each start replaces it.
    stop: Option<Arc<AtomicBool>>,
}

/// The whole rack: the transmitters, the receivers and the NDI sources that the finder hears.
///
/// Why: one mutex holds all the rack's state, so that the API reads one consistent picture.
struct State {
    tx: Vec<Tx>,
    rx: Vec<Rx>,
    /// (name, url) of each NDI source, sorted by name.
    sources: Vec<(String, String)>,
}

/// Gives the rack's state. The first call makes it.
///
/// Why: the API, the threads and the store use the same state. A static makes it available to all of them.
fn st() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(State {
            tx: (1..=SLOTS).map(|n| Tx { name: default_tx_name(n), ..Default::default() }).collect(),
            rx: (1..=SLOTS).map(|_| Rx::default()).collect(),
            sources: Vec::new(),
        })
    })
}

/// Changes peak values (linear, 1.0 = 0 dBFS) into dBFS with one decimal. A value below 1e-6 gives −120.
///
/// Why: the face's meters take dBFS.
fn db(v: &[f32]) -> Vec<f64> {
    v.iter().map(|p| if *p > 1e-6 { (20.0 * (*p as f64).log10() * 10.0).round() / 10.0 } else { -120.0 }).collect()
}

/// Gives the state of the NDI runtime as JSON: {loaded, version, path, error}.
///
/// Why: the face shows NO NDI and the reason when the runtime is not loaded.
fn runtime() -> Value {
    // Force a try when the runtime is not loaded, so that a runtime installed while the Tap runs shows at once.
    match ndi::load(true) {
        Ok(n) => json!({"loaded": true, "version": n.version(), "path": n.path, "error": ""}),
        Err(e) => json!({"loaded": false, "version": "", "path": "", "error": e}),
    }
}

/// Gives the whole rack as JSON (the reply to GET /api/ndi).
///
/// Why: the face, the plugin's signal path and the parameters read all their values from this reply.
pub fn status() -> Value {
    let g = lock(st());
    let refused = wbs_common::profile::refuse_transmit();
    let tx: Vec<Value> = g.tx.iter().enumerate().map(|(k, t)| json!({
        "n": k + 1, "enable": t.enable, "name": t.name, "src": t.src, "src_label": t.src_label,
        "channels": t.channels, "rate": t.rate, "connections": t.connections, "dbfs": db(&t.peak), "tally": tally::json(t.tally),
        "sending": t.enable && refused.is_none() && t.error.is_empty() && t.channels > 0,
        "error": refused.clone().filter(|_| t.enable).unwrap_or_else(|| t.error.clone()),
    })).collect();
    let rx: Vec<Value> = g.rx.iter().enumerate().map(|(k, r)| {
        let age = r.last.map(|t| (t.elapsed().as_secs_f64() * 10.0).round() / 10.0).unwrap_or(-1.0);
        json!({
            "n": k + 1, "enable": r.enable, "source": r.source, "flow": rx_flow_id(k + 1),
            "label": rx_label(k + 1), "channels": r.channels, "rate": r.rate, "connections": r.connections, "age_s": age,
            "slips": r.slips, "buffer_ms": r.buffer_ms, "receiving": r.enable && (0.0..1.0).contains(&age), "dbfs": db(&r.peak), "error": r.error, "tally": tally::json(r.tally),
            "sender": r.sender.as_ref().map(|s| json!({"device_id": s.device_id, "tx": s.tx})),
        })
    }).collect();
    let sources: Vec<Value> = g.sources.iter().map(|(n, u)| json!({"name": n, "url": u})).collect();
    json!({"runtime": runtime(), "sources": sources, "tx": tx, "rx": rx, "refused": refused})
}

/// Gives each transmitter and each receiver as a device (for GET /api/plugins).
///
/// Why: the host lists every device of every plugin, with the flows that it reads and writes.
pub fn devices() -> Vec<wbs_plugin::Device> {
    let g = lock(st());
    let mut d: Vec<wbs_plugin::Device> = g.tx.iter().enumerate().map(|(k, t)| wbs_plugin::Device {
        id: format!("ntx-{}", k + 1),
        label: format!("NDI TX {} {}", k + 1, t.name),
        kind: "ndi-sender".into(),
        on: t.enable,
        writes: vec![],
        reads: (!t.src.is_empty()).then(|| t.src.clone()).into_iter().collect(),
        endpoints: vec!["/api/ndi".into()],
        extra: json!({"name": t.name, "connections": t.connections}),
    }).collect();
    d.extend(g.rx.iter().enumerate().map(|(k, r)| wbs_plugin::Device {
        id: format!("nrx-{}", k + 1),
        label: format!("NDI RX {}", k + 1),
        kind: "ndi-receiver".into(),
        on: r.enable,
        writes: vec![rx_flow_id(k + 1)],
        reads: vec![],
        endpoints: vec!["/api/ndi".into()],
        extra: json!({"source": r.source, "channels": r.channels, "rate": r.rate}),
    }));
    d
}

/// Reads the slot number `n` (1 … 4) of a POST and gives its index (0 … 3).
///
/// Why: each POST names one transmitter or one receiver. A wrong number gives an error, not a panic.
fn slot(d: &Map<String, Value>) -> Result<usize, String> {
    let n = d.get("n").and_then(Value::as_u64).ok_or("n: 1 … 4")? as usize;
    if (1..=SLOTS).contains(&n) { Ok(n - 1) } else { Err(format!("n: 1 … {SLOTS}")) }
}

/// Tells if this POST turns a transmitter on.
///
/// Why: the plugin refuses such a POST while the install profile allows no transmitter.
pub fn would_start(d: &Map<String, Value>) -> bool {
    d.get("tx").and_then(Value::as_object).and_then(|t| t.get("enable")).and_then(Value::as_bool) == Some(true)
}

/// Applies one POST /api/ndi, saves the settings and gives the rack (as `status`).
///
/// Why: this is the only path that changes a transmitter or a receiver. It starts the thread again only when a
/// setting that the thread uses changes.
pub fn post(d: &Map<String, Value>) -> Result<Value, String> {
    if let Some(t) = d.get("tx").and_then(Value::as_object) {
        let k = slot(t)?;
        if let Some(f) = t.get("src").and_then(Value::as_str).and_then(|s| feeds_back(k, s)) {
            return Err(format!("NDI TX {} cannot send {f}: an NDI RX takes this transmitter back into it (it would feed back)", k + 1));
        }
        let mut restart = false;
        {
            let mut g = lock(st());
            let x = &mut g.tx[k];
            if let Some(v) = t.get("enable") {
                x.enable = v.as_bool().ok_or("enable must be true or false")?;
                restart = true;
            }
            if let Some(v) = t.get("src") {
                let s = v.as_str().ok_or("src must be a flow id")?.to_string();
                restart |= s != x.src;
                x.src = s;
                x.src_label.clear();
            }
            if let Some(v) = t.get("name") {
                let s = v.as_str().ok_or("name must be text")?.trim().to_string();
                let s = if s.is_empty() { default_tx_name(k + 1) } else { s.chars().take(32).collect() };
                restart |= s != x.name;
                x.name = s;
            }
        }
        if restart {
            tx::run(k);
        }
    }
    if let Some(r) = d.get("rx").and_then(Value::as_object) {
        let k = slot(r)?;
        let mut restart = false;
        {
            let mut g = lock(st());
            let x = &mut g.rx[k];
            if let Some(v) = r.get("enable") {
                x.enable = v.as_bool().ok_or("enable must be true or false")?;
                restart = true;
            }
            if let Some(v) = r.get("source") {
                let s = v.as_str().ok_or("source must be an NDI source name")?.to_string();
                restart |= s != x.source;
                x.source = s;
            }
        }
        if restart {
            rx::run(k);
        }
    }
    store::save();
    Ok(status())
}

/// Gives the receiver flow (wbs-ndi-rx<m>) through which flow `src` would feed transmitter `k` (0 … 3) back to
/// itself, or None. That is a receiver on the path of `src` whose NDI source is transmitter `k` of this Tap.
///
/// Why: COMS.WBSps.ca#2. A receiver that takes our own transmitter makes a loop when the transmitter sends a flow
/// that the receiver feeds. The path walk (wbs_plugin::path) finds the receivers on the path of `src`. Call it
/// without the state lock: the walk reads the status of each application.
fn feeds_back(k: usize, src: &str) -> Option<String> {
    let st = status();
    wbs_plugin::path::upstream(src).into_iter().find(|f| {
        let Some(m) = f.strip_prefix("wbs-ndi-rx").and_then(|m| m.parse::<usize>().ok()).and_then(|m| m.checked_sub(1)) else {
            return false;
        };
        plugin::rx_own_tx(&st, m) == Some(k)
    })
}

/// Starts one finder thread. Each 1 s, it puts the NDI sources that it hears into the rack's state.
///
/// Why: the face's SOURCE list shows these sources. One finder serves all four receivers. While the runtime is
/// not loaded, the thread waits and tries again each 5 s (ndi::lib itself tries to load each 30 s), so that the
/// finder starts when the runtime is installed while the Tap runs.
fn run_finder() {
    std::thread::Builder::new().name("ndi-find".into()).spawn(|| {
        let f = loop {
            if let Some(f) = ndi::Finder::new() {
                break f;
            }
            std::thread::sleep(Duration::from_secs(5));
        };
        loop {
            let mut s = f.sources();
            s.sort();
            lock(st()).sources = s;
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
    if let Err(e) = ndi::lib() {
        wbs_log::info("ndi", &e);
    }
    run_finder();
    tally::publish_all();
    tally::run();
    for k in 0..SLOTS {
        tx::run(k);
        rx::run(k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that the devices list has four transmitters, then four receivers, and the receivers' flows.
    #[test]
    fn devices_four_senders_four_receivers() {
        let d = devices();
        let ids: Vec<&str> = d.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["ntx-1", "ntx-2", "ntx-3", "ntx-4", "nrx-1", "nrx-2", "nrx-3", "nrx-4"]);
        assert_eq!(d[4].writes, ["wbs-ndi-rx1"]);
    }

    /// Checks the loop guard (COMS.WBSps.ca#2): NDI RX 2 takes our own NDI TX 3, a fake application makes
    /// "ndi-test-out" from wbs-ndi-rx2. TX 3 cannot send ndi-test-out; TX 1 can, and TX 3 can send another flow.
    #[test]
    fn a_transmitter_cannot_send_its_own_receiver() {
        wbs_plugin::path::provide(plugin::hop);
        wbs_plugin::path::provide(|f| (f == "ndi-test-out").then(|| wbs_plugin::path::Hop::new().flow("wbs-ndi-rx2")));
        {
            let mut g = lock(st());
            let name = g.tx[2].name.clone();
            g.rx[1].source = format!("{} ({name})", wbs_sdp::host_name().to_ascii_uppercase());
        }
        assert_eq!(feeds_back(2, "ndi-test-out").as_deref(), Some("wbs-ndi-rx2"));
        assert_eq!(feeds_back(0, "ndi-test-out"), None);
        assert_eq!(feeds_back(2, "ndi-test-other"), None);
        lock(st()).rx[1].source.clear();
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
