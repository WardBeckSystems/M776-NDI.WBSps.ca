// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! NDI® audio in and out of the MXL pool (the XTM's MOIP → NDI rack; user, 2026-12-12: "in the MOIP i would like to
//! use the NDI SDK to transmit and recieve NDI"). Built on the NDI SDK's runtime, loaded when the Tap starts (ndi.rs);
//! without it the rack says so and nothing else changes.
//!
//!   NDI TX 1 … 4   transmitters: each sends one MXL flow (any width, its rate) as an NDI audio source named
//!               "<THIS MACHINE> (<NAME>)". SEND on/off; refused while the install profile allows no transmitter.
//!   NDI RX 1 … 4   receivers: each takes one NDI source (audio only, video never asked for) and writes it into
//!               the MXL pool as wbs-ndi-rx<n> ("NDI RX n"), as wide as the source and at its rate. The flow is
//!               always there (silence while nothing comes), so the router and the receivers can patch it.
//!
//! GET  /api/ndi    {runtime: {loaded, version, path, error}, sources: [{name, url}], tx: [...], rx: [...]}
//! POST /api/ndi    {"tx": {"n": 1, "enable": true, "src": "<flow id>", "name": "WBS NDI 1"}}
//!                  {"rx": {"n": 1, "enable": true, "source": "<NDI source name>"}}
//! Kept in ndi.json beside the log.

pub mod ndi;
mod plugin;
pub use plugin::plug;

use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wbs_mxl::{engine, MxlFlow};
use wbs_rackio::{lock, peaks, Reader, MAX_BLOCK, MAX_CHANNELS, RING_S};

/// Transmitters and receivers in the rack.
pub const SLOTS: usize = 4;

pub fn rx_flow_id(n: usize) -> String {
    format!("wbs-ndi-rx{n}")
}
fn rx_label(n: usize) -> String {
    format!("NDI RX {n}")
}
fn default_tx_name(n: usize) -> String {
    format!("WBS NDI {n}")
}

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
    stop: Option<Arc<AtomicBool>>,
}

#[derive(Default)]
struct Rx {
    enable: bool,
    source: String,
    channels: usize,
    rate: u32,
    connections: i32,
    last: Option<Instant>,
    flow: Option<Arc<MxlFlow>>,
    peak: Vec<f32>,
    error: String,
    stop: Option<Arc<AtomicBool>>,
}

struct State {
    tx: Vec<Tx>,
    rx: Vec<Rx>,
    sources: Vec<(String, String)>,
}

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

fn db(v: &[f32]) -> Vec<f64> {
    v.iter().map(|p| if *p > 1e-6 { (20.0 * (*p as f64).log10() * 10.0).round() / 10.0 } else { -120.0 }).collect()
}

fn runtime() -> Value {
    match ndi::lib() {
        Ok(n) => json!({"loaded": true, "version": n.version(), "path": n.path, "error": ""}),
        Err(e) => json!({"loaded": false, "version": "", "path": "", "error": e}),
    }
}

pub fn status() -> Value {
    let g = lock(st());
    let refused = wbs_common::profile::refuse_transmit();
    let tx: Vec<Value> = g.tx.iter().enumerate().map(|(k, t)| json!({
        "n": k + 1, "enable": t.enable, "name": t.name, "src": t.src, "src_label": t.src_label,
        "channels": t.channels, "rate": t.rate, "connections": t.connections, "dbfs": db(&t.peak),
        "sending": t.enable && refused.is_none() && t.error.is_empty() && t.channels > 0,
        "error": refused.clone().filter(|_| t.enable).unwrap_or_else(|| t.error.clone()),
    })).collect();
    let rx: Vec<Value> = g.rx.iter().enumerate().map(|(k, r)| {
        let age = r.last.map(|t| (t.elapsed().as_secs_f64() * 10.0).round() / 10.0).unwrap_or(-1.0);
        json!({
            "n": k + 1, "enable": r.enable, "source": r.source, "flow": rx_flow_id(k + 1),
            "label": rx_label(k + 1), "channels": r.channels, "rate": r.rate, "connections": r.connections, "age_s": age,
            "receiving": r.enable && (0.0..1.0).contains(&age), "dbfs": db(&r.peak), "error": r.error,
        })
    }).collect();
    let sources: Vec<Value> = g.sources.iter().map(|(n, u)| json!({"name": n, "url": u})).collect();
    json!({"runtime": runtime(), "sources": sources, "tx": tx, "rx": rx, "refused": refused})
}

/// Every transmitter and receiver as a device (GET /api/plugins).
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

fn slot(d: &Map<String, Value>) -> Result<usize, String> {
    let n = d.get("n").and_then(Value::as_u64).ok_or("n: 1 … 4")? as usize;
    if (1..=SLOTS).contains(&n) { Ok(n - 1) } else { Err(format!("n: 1 … {SLOTS}")) }
}

/// Would this POST start a transmitter? (refused while the install profile allows none)
pub fn would_start(d: &Map<String, Value>) -> bool {
    d.get("tx").and_then(Value::as_object).and_then(|t| t.get("enable")).and_then(Value::as_bool) == Some(true)
}

/// Apply one POST; the reply is the rack.
pub fn post(d: &Map<String, Value>) -> Result<Value, String> {
    if let Some(t) = d.get("tx").and_then(Value::as_object) {
        let k = slot(t)?;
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
            run_tx(k);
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
            run_rx(k);
        }
    }
    save();
    Ok(status())
}

// ---------------------------------------------------------------------------
// the finder: one, for the rack's source lists
// ---------------------------------------------------------------------------

fn run_finder() {
    std::thread::Builder::new().name("ndi-find".into()).spawn(|| {
        let Some(f) = ndi::Finder::new() else { return };
        loop {
            let mut s = f.sources();
            s.sort();
            lock(st()).sources = s;
            std::thread::sleep(Duration::from_secs(1));
        }
    }).ok();
}

// ---------------------------------------------------------------------------
// transmitters
// ---------------------------------------------------------------------------

fn run_tx(k: usize) {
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
            return;
        }
    }
    std::thread::Builder::new().name(format!("ndi-tx{}", k + 1)).spawn(move || tx_worker(k, &stop)).ok();
}

fn tx_worker(k: usize, stop: &AtomicBool) {
    let (src, name) = { let g = lock(st()); (g.tx[k].src.clone(), g.tx[k].name.clone()) };
    let mut r: Option<Reader> = None;
    let mut sender: Option<ndi::Sender> = None;
    let mut cursor = 0usize;
    let mut tries = Instant::now() - Duration::from_secs(10);
    let mut counted = Instant::now();
    while !stop.load(Ordering::Acquire) {
        // the install profile allows no transmitter: the sender goes (enable kept)
        if wbs_common::profile::refuse_transmit().is_some() {
            sender = None;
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
        let Some(head) = x.head() else {
            r = None;
            continue;
        };
        let len = x.len().max(1);
        let mut a = (head + len - cursor) % len;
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
            let mut g = lock(st());
            peaks(&block, &mut g.tx[k].peak);
            if counted.elapsed() >= Duration::from_millis(500) {
                counted = Instant::now();
                g.tx[k].connections = s.connections();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// receivers
// ---------------------------------------------------------------------------

/// The receiver's flow at this width and rate (made again on a change).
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

fn run_rx(k: usize) {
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
    }
    std::thread::Builder::new().name(format!("ndi-rx{}", k + 1)).spawn(move || rx_worker(k, &stop)).ok();
}

fn rx_worker(k: usize, stop: &AtomicBool) {
    let (enable, source) = { let g = lock(st()); (g.rx[k].enable, g.rx[k].source.clone()) };
    // the flow is always there for the router: silence at 48 kHz stereo until a source sets its shape
    let (ch, rate) = { let g = lock(st()); (g.rx[k].channels.max(2), if g.rx[k].rate == 0 { 48000 } else { g.rx[k].rate }) };
    let mut flow = rx_flow(k, ch, rate);
    let mut recv: Option<ndi::Receiver> = None;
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
                        lock(st()).rx[k].error.clear();
                        recv = Some(x);
                    }
                    None => lock(st()).rx[k].error = format!("could not receive \"{source}\""),
                },
            }
        }
        let got = match &recv {
            Some(x) => match x.capture(50) {
                Ok(a) => a,
                Err(ndi::Lost) => {
                    lock(st()).rx[k].error = format!("\"{source}\": connection lost");
                    recv = None;
                    None
                }
            },
            None => {
                std::thread::sleep(Duration::from_millis(20));
                None
            }
        };
        if let Some(a) = got {
            let ch = a.chans.len().min(MAX_CHANNELS);
            if ch != flow.channel_count || a.rate != flow.sample_rate {
                flow = rx_flow(k, ch, a.rate);
            }
            wbs_mxl::write_planar(&flow, &a.chans[..ch]);
            let f: Vec<Vec<f32>> = a.chans.iter().take(ch).map(|c| c.iter().map(|v| *v as f32).collect()).collect();
            let mut g = lock(st());
            peaks(&f, &mut g.rx[k].peak);
            g.rx[k].last = Some(Instant::now());
            quiet = Instant::now();
        } else if quiet.elapsed() >= Duration::from_millis(20) {
            // nothing came: silence on the clock, so readers of the flow run on
            let n = ((flow.sample_rate as f64 * quiet.elapsed().as_secs_f64()) as usize).min(MAX_BLOCK);
            quiet = Instant::now();
            wbs_mxl::write_planar(&flow, &vec![vec![0.0f64; n]; flow.channel_count]);
            let mut g = lock(st());
            let held = &mut g.rx[k].peak;
            for p in held.iter_mut() {
                *p *= 0.9;
            }
        }
        if counted.elapsed() >= Duration::from_millis(500) {
            counted = Instant::now();
            lock(st()).rx[k].connections = recv.as_ref().map_or(0, |x| x.connections());
        }
    }
}

// ---------------------------------------------------------------------------
// kept
// ---------------------------------------------------------------------------

fn file() -> PathBuf {
    wbs_log::log_path().with_file_name("ndi.json")
}

fn save() {
    let v = {
        let g = lock(st());
        json!({
            "tx": g.tx.iter().map(|t| json!({"enable": t.enable, "src": t.src, "name": t.name})).collect::<Vec<_>>(),
            "rx": g.rx.iter().map(|r| json!({"enable": r.enable, "source": r.source})).collect::<Vec<_>>(),
        })
    };
    if let Err(e) = std::fs::write(file(), serde_json::to_string_pretty(&v).unwrap_or_default()) {
        wbs_log::warn("ndi", &format!("could not save {}: {e}", file().display()));
    }
}

fn load() {
    let Some(v) = std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return };
    let mut g = lock(st());
    for (k, t) in v["tx"].as_array().into_iter().flatten().take(SLOTS).enumerate() {
        let x = &mut g.tx[k];
        x.enable = t["enable"].as_bool().unwrap_or(false);
        x.src = t["src"].as_str().unwrap_or_default().to_string();
        x.name = t["name"].as_str().filter(|s| !s.is_empty()).map(String::from).unwrap_or_else(|| default_tx_name(k + 1));
    }
    for (k, r) in v["rx"].as_array().into_iter().flatten().take(SLOTS).enumerate() {
        g.rx[k].enable = r["enable"].as_bool().unwrap_or(false);
        g.rx[k].source = r["source"].as_str().unwrap_or_default().to_string();
    }
}

/// The rack as it was saved: the receivers' flows always there, the senders and receivers that were on, on again.
pub fn start() {
    load();
    if ndi::lib().is_ok() {
        run_finder();
    } else if let Err(e) = ndi::lib() {
        wbs_log::info("ndi", e);
    }
    for k in 0..SLOTS {
        run_tx(k);
        run_rx(k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_four_senders_four_receivers() {
        let d = devices();
        let ids: Vec<&str> = d.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["ntx-1", "ntx-2", "ntx-3", "ntx-4", "nrx-1", "nrx-2", "nrx-3", "nrx-4"]);
        assert_eq!(d[4].writes, ["wbs-ndi-rx1"]);
    }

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
