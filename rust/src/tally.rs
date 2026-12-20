// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The NDI (Network Device Interface) tallies (NDI.WBSps.ca#4): what the NDI receivers of our transmitters say, and what our receivers say back.
//!
//! Why a separate file: the tallies are one job, apart from the audio of the transmitters (transmitters.rs) and of the
//! receivers (receivers.rs).
//!
//! - Transmit: each transmitter reads its tally from the SDK (Software Development Kit) (transmitters.rs, each 500
//!   milliseconds) and gives it to `transmitter_tally`. It goes into
//!   GET /api/ndi as tx[n].tally {program, preview} and into the Tap's tally store (the library wbs-tally) as
//!   ndi/tx<n>/program and ndi/tx<n>/preview. NMOS-IS-07 serves each one as an IS-07 event source.
//! - program/<flow id>: true while a transmitter that sends that flow is on program. Why: COMS reads
//!   program/wbs-coms-mic<n> and lights the M755 of turret n red, without a dependency on this crate. This rack is
//!   the only writer of program/… today.
//! - Receive: `run` looks each 2 seconds for each receiver's flow (wbs-ndi-rx<n>) in the reads of a ROUTER output that is on
//!   (the router plugin's devices, as GET /api/plugins lists them). Such a receiver is "routed live": it sends PROGRAM
//!   upstream (receivers.rs). rx[n].tally in GET /api/ndi is what it sends. It never sends PREVIEW.

use crate::ndi::Tally;
use crate::{receiver_flow_id, state, SLOTS};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;
use wbs_rackio::lock;

/// Gives a tally as JSON (JavaScript Object Notation): {program, preview}. Why: GET /api/ndi gives tx[n].tally and
/// rx[n].tally in this shape.
pub(crate) fn json(tally: Tally) -> Value {
    json!({"program": tally.on_program, "preview": tally.on_preview})
}

/// The flows whose program/<flow> tally this rack last set true. Why: a flow that leaves program must go false.
static ON_PROGRAM: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Sets the tally of transmitter `index` (0 … 3): in the rack's state, in ndi/tx<n>/program and /preview, and in
/// program/<flow> of each flow that a transmitter sends.
///
/// Why: transmitters.rs calls it with each tally that it reads, and with "off" when the sender goes. Only a change does work.
pub(crate) fn transmitter_tally(index: usize, tally: Tally) {
    let flows: Vec<(String, bool)> = {
        let mut rack = lock(state());
        if rack.transmitters[index].tally == tally && rack.transmitters[index].tally_set {
            return;
        }
        rack.transmitters[index].tally = tally;
        rack.transmitters[index].tally_set = true;
        rack.transmitters.iter().map(|transmitter| (transmitter.flow.clone(), transmitter.tally.on_program)).collect()
    };
    let number = index + 1;
    wbs_tally::set(&format!("ndi/tx{number}/program"), &format!("NDI TX {number} · PROGRAM"), "NDI", json!(tally.on_program), "ndi");
    wbs_tally::set(&format!("ndi/tx{number}/preview"), &format!("NDI TX {number} · PREVIEW"), "NDI", json!(tally.on_preview), "ndi");
    let on: BTreeSet<String> = flows.into_iter().filter(|(flow, on_program)| *on_program && !flow.is_empty()).map(|(flow, _)| flow).collect();
    let mut was = lock(&ON_PROGRAM);
    for flow in was.union(&on) {
        wbs_tally::set(&format!("program/{flow}"), &format!("PROGRAM · {flow}"), "NDI", json!(on.contains(flow)), "ndi");
    }
    *was = on;
}

/// The plugins whose devices put a flow on air: the ROUTER (its outputs go to the transmitters and the sound card).
///
/// Why: only these are asked. Not every plugin: one sweep of all plugins' devices took 2 seconds (one plugin's devices
/// waited 4 seconds on its lock, measured 2026-12-13 on a dry-run Tap), too slow for a tally.
const ROUTERS: [&str; 1] = ["router"];

/// Gives, for each receiver, whether a device that is on reads its flow. `devices` are (plugin name, device); only
/// the plugins in ROUTERS count.
///
/// Why: `run` uses it with the registered plugins; the test gives its own list. The devices list, not the flows of the
/// pool: a router output's ring is made on demand, so it is not always in the pool.
pub(crate) fn routed_live(devices: &[(&str, wbs_plugin::Device)]) -> [bool; SLOTS] {
    let ids: Vec<String> = (1..=SLOTS).map(receiver_flow_id).collect();
    let mut live = [false; SLOTS];
    for (_, device) in devices.iter().filter(|(plugin, device)| ROUTERS.contains(plugin) && device.on) {
        for flow in &device.reads {
            if let Some(index) = ids.iter().position(|id| id == flow) {
                live[index] = true;
            }
        }
    }
    live
}

/// The thread of the receivers' tallies: each 2 seconds, it sets rx[index].tally from `routed_live` (receivers.rs sends it).
///
/// Why: a vision mixer or NDI Studio Monitor that sends to us shows its own tally when we put it on air. It asks the
/// ROUTERS for their devices only while a receiver is on.
pub(crate) fn run() {
    std::thread::Builder::new().name("ndi-tally".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_secs(2));
        if wbs_common::is_shutting_down() {
            return;
        }
        let on: Vec<bool> = lock(state()).receivers.iter().map(|receiver| receiver.enable && !receiver.source.is_empty()).collect();
        let live = if on.contains(&true) {
            let devices: Vec<(&str, wbs_plugin::Device)> =
                wbs_plugin::plugins().into_iter().filter(|plugin| ROUTERS.contains(&plugin.name())).flat_map(|plugin| plugin.devices().into_iter().map(move |device| (plugin.name(), device))).collect();
            routed_live(&devices)
        } else {
            [false; SLOTS]
        };
        let mut rack = lock(state());
        for (index, receiver) in rack.receivers.iter_mut().enumerate() {
            receiver.tally = Tally { on_program: live[index] && on[index], on_preview: false };
        }
    }).ok();
}

/// Publishes every transmitter's tally as off. Why: start() calls it, so that the IS-07 sources exist from the start.
pub(crate) fn publish_all() {
    for index in 0..SLOTS {
        transmitter_tally(index, Tally::default());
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
        let device = |on: bool, reads: &[&str]| wbs_plugin::Device {
            id: "d".into(), label: "D".into(), kind: "k".into(), on, writes: vec![], reads: reads.iter().map(|flow| flow.to_string()).collect(),
            endpoints: vec![], extra: json!({}),
        };
        let devices = [
            ("router", device(true, &["wbs-ndi-rx2", "other"])),
            ("router", device(false, &["wbs-ndi-rx3"])),
            ("ndi", device(true, &["wbs-ndi-rx4"])),
            ("faders", device(true, &["wbs-ndi-rx1"])),
        ];
        assert_eq!(routed_live(&devices), [false, true, false, false]);
    }

    /// Checks that PROGRAM of a transmitter sets ndi/tx<n>/program and program/<its flow>, and that both go off.
    #[test]
    fn program_lights_the_flow_tally() {
        lock(state()).transmitters[3].flow = "wbs-coms-mic4".into();
        transmitter_tally(3, Tally { on_program: true, on_preview: true });
        assert_eq!(wbs_tally::value("ndi/tx4/program"), Some(json!(true)));
        assert_eq!(wbs_tally::value("ndi/tx4/preview"), Some(json!(true)));
        assert_eq!(wbs_tally::value("program/wbs-coms-mic4"), Some(json!(true)));
        assert_eq!(crate::status()["tx"][3]["tally"], json!({"program": true, "preview": true}));
        transmitter_tally(3, Tally::default());
        assert_eq!(wbs_tally::value("program/wbs-coms-mic4"), Some(json!(false)));
        assert_eq!(wbs_tally::value("ndi/tx4/program"), Some(json!(false)));
        lock(state()).transmitters[3].flow.clear();
    }
}
