// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The NDI tallies (NDI.WBSps.ca#4): what the NDI receivers of our transmitters say, and what our receivers say back.
//!
//! Why a separate file: the tallies are one job, apart from the audio of the transmitters (tx.rs) and of the
//! receivers (rx.rs).
//!
//! - TX: each transmitter reads its tally from the SDK (tx.rs, each 500 ms) and gives it to `tx_tally`. It goes into
//!   GET /api/ndi as tx[n].tally {program, preview} and into the Tap's tally store (the library wbs-tally) as
//!   ndi/tx<n>/program and ndi/tx<n>/preview. NMOS-IS-07 serves each one as an IS-07 event source.
//! - program/<flow id>: true while a transmitter that sends that flow is on program. Why: COMS reads
//!   program/wbs-coms-mic<n> and lights the M755 of turret n red, without a dependency on this crate. This rack is
//!   the only writer of program/… today.
//! - RX: `run` looks each 2 s for each receiver's flow (wbs-ndi-rx<n>) in the reads of a ROUTER output that is on
//!   (the router plugin's devices, as GET /api/plugins lists them). Such a receiver is "routed live": it sends PROGRAM
//!   upstream (rx.rs). rx[n].tally in GET /api/ndi is what it sends. It never sends PREVIEW.

use crate::ndi::Tally;
use crate::{rx_flow_id, st, SLOTS};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;
use wbs_rackio::lock;

/// Gives a tally as JSON: {program, preview}. Why: GET /api/ndi gives tx[n].tally and rx[n].tally in this shape.
pub(crate) fn json(t: Tally) -> Value {
    json!({"program": t.on_program, "preview": t.on_preview})
}

/// The flows whose program/<flow> tally this rack last set true. Why: a flow that leaves program must go false.
static ON_PROGRAM: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Sets the tally of transmitter `k` (0 … 3): in the rack's state, in ndi/tx<n>/program and /preview, and in
/// program/<flow> of each flow that a transmitter sends.
///
/// Why: tx.rs calls it with each tally that it reads, and with "off" when the sender goes. Only a change does work.
pub(crate) fn tx_tally(k: usize, t: Tally) {
    let srcs: Vec<(String, bool)> = {
        let mut g = lock(st());
        if g.tx[k].tally == t && g.tx[k].tally_set {
            return;
        }
        g.tx[k].tally = t;
        g.tx[k].tally_set = true;
        g.tx.iter().map(|x| (x.src.clone(), x.tally.on_program)).collect()
    };
    let n = k + 1;
    wbs_tally::set(&format!("ndi/tx{n}/program"), &format!("NDI TX {n} · PROGRAM"), "NDI", json!(t.on_program), "ndi");
    wbs_tally::set(&format!("ndi/tx{n}/preview"), &format!("NDI TX {n} · PREVIEW"), "NDI", json!(t.on_preview), "ndi");
    let on: BTreeSet<String> = srcs.into_iter().filter(|(f, p)| *p && !f.is_empty()).map(|(f, _)| f).collect();
    let mut was = lock(&ON_PROGRAM);
    for f in was.union(&on) {
        wbs_tally::set(&format!("program/{f}"), &format!("PROGRAM · {f}"), "NDI", json!(on.contains(f)), "ndi");
    }
    *was = on;
}

/// The plugins whose devices put a flow on air: the ROUTER (its outputs go to the transmitters and the sound card).
///
/// Why: only these are asked. Not every plugin: one sweep of all plugins' devices took 2 s (one plugin's devices
/// waited 4 s on its lock, measured 2026-12-13 on a dry-run Tap), too slow for a tally.
const ROUTERS: [&str; 1] = ["router"];

/// Gives, for each receiver, whether a device that is on reads its flow. `devices` are (plugin name, device); only
/// the plugins in ROUTERS count.
///
/// Why: `run` uses it with the registered plugins; the test gives its own list. The devices list, not the flows of the
/// pool: a router output's ring is made on demand, so it is not always in the pool.
pub(crate) fn routed_live(devices: &[(&str, wbs_plugin::Device)]) -> [bool; SLOTS] {
    let ids: Vec<String> = (1..=SLOTS).map(rx_flow_id).collect();
    let mut live = [false; SLOTS];
    for (_, d) in devices.iter().filter(|(p, d)| ROUTERS.contains(p) && d.on) {
        for f in &d.reads {
            if let Some(k) = ids.iter().position(|id| id == f) {
                live[k] = true;
            }
        }
    }
    live
}

/// The thread of the receivers' tallies: each 2 s, it sets rx[k].tally from `routed_live` (rx.rs sends it).
///
/// Why: a vision mixer or NDI Studio Monitor that sends to us shows its own tally when we put it on air. It asks the
/// ROUTERS for their devices only while a receiver is on.
pub(crate) fn run() {
    std::thread::Builder::new().name("ndi-tally".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_secs(2));
        if wbs_common::is_shutting_down() {
            return;
        }
        let on: Vec<bool> = lock(st()).rx.iter().map(|r| r.enable && !r.source.is_empty()).collect();
        let live = if on.contains(&true) {
            let devices: Vec<(&str, wbs_plugin::Device)> =
                wbs_plugin::plugins().into_iter().filter(|p| ROUTERS.contains(&p.name())).flat_map(|p| p.devices().into_iter().map(move |d| (p.name(), d))).collect();
            routed_live(&devices)
        } else {
            [false; SLOTS]
        };
        let mut g = lock(st());
        for (k, r) in g.rx.iter_mut().enumerate() {
            r.tally = Tally { on_program: live[k] && on[k], on_preview: false };
        }
    }).ok();
}

/// Publishes every transmitter's tally as off. Why: start() calls it, so that the IS-07 sources exist from the start.
pub(crate) fn publish_all() {
    for k in 0..SLOTS {
        tx_tally(k, Tally::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks the tally JSON shape of GET /api/ndi.
    #[test]
    fn tally_json_shape() {
        assert_eq!(json(Tally { on_program: true, on_preview: false }), json!({"program": true, "preview": false}));
    }

    /// Checks that a receiver is live only when a router output that is on reads its flow.
    #[test]
    fn routed_live_needs_a_device_that_is_on() {
        let dev = |on: bool, reads: &[&str]| wbs_plugin::Device {
            id: "d".into(), label: "D".into(), kind: "k".into(), on, writes: vec![], reads: reads.iter().map(|r| r.to_string()).collect(),
            endpoints: vec![], extra: json!({}),
        };
        let devices = [
            ("router", dev(true, &["wbs-ndi-rx2", "other"])),
            ("router", dev(false, &["wbs-ndi-rx3"])),
            ("ndi", dev(true, &["wbs-ndi-rx4"])),
            ("faders", dev(true, &["wbs-ndi-rx1"])),
        ];
        assert_eq!(routed_live(&devices), [false, true, false, false]);
    }

    /// Checks that PROGRAM of a transmitter sets ndi/tx<n>/program and program/<its flow>, and that both go off.
    #[test]
    fn program_lights_the_flow_tally() {
        lock(st()).tx[3].src = "wbs-coms-mic4".into();
        tx_tally(3, Tally { on_program: true, on_preview: true });
        assert_eq!(wbs_tally::value("ndi/tx4/program"), Some(json!(true)));
        assert_eq!(wbs_tally::value("ndi/tx4/preview"), Some(json!(true)));
        assert_eq!(wbs_tally::value("program/wbs-coms-mic4"), Some(json!(true)));
        assert_eq!(crate::status()["tx"][3]["tally"], json!({"program": true, "preview": true}));
        tx_tally(3, Tally::default());
        assert_eq!(wbs_tally::value("program/wbs-coms-mic4"), Some(json!(false)));
        assert_eq!(wbs_tally::value("ndi/tx4/program"), Some(json!(false)));
        lock(st()).tx[3].src.clear();
    }
}
