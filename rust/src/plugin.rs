// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The plugin that connects the NDI (Network Device Interface) rack to the Tap host: /api/ndi, the parameters and the signal path of the
//! receivers' flows.
//!
//! Why a separate file: the host contract (wbs_plugin) is one job, apart from the rack (lib.rs). The host calls
//! `plug` once.

use wbs_plugin::reply::{loads_object, refused};
use wbs_plugin::{json_reply, Plugin, RouteResult};

/// The NDI plugin for the host.
///
/// Why: the host sends each GET and POST on /api/ndi to this plugin and lists its devices.
struct NdiPlugin;

impl Plugin for NdiPlugin {
    wbs_plugin::endpoints!();
    /// Gives the plugin's name, "ndi". Why: the host lists and logs the plugin by this name.
    fn name(&self) -> &'static str {
        "ndi"
    }
    /// Gives the transmitters and the receivers as devices. Why: GET /api/plugins lists them.
    fn devices(&self) -> Vec<wbs_plugin::Device> {
        crate::devices()
    }
    /// Answers GET /api/ndi with the rack. Why: the face polls this path.
    fn get(&self, path: &str, _query: &str) -> Option<RouteResult> {
        (path == "/api/ndi").then(|| Ok(json_reply(&crate::status())))
    }
    /// Applies a POST /api/ndi. It refuses a POST that turns a transmitter on while the install profile allows no
    /// transmitter.
    ///
    /// Why: an install without transmit rights must not send audio onto the network.
    /// Keeps the repeats of a held TEST out of the host's log. Why: the page repeats the hold each second.
    fn quiet_post(&self, path: &str, body: &str) -> bool {
        path == "/api/ndi" && body.contains("\"test\"") && body.contains("\"holder\"")
    }
    fn post(&self, path: &str, body: &str) -> Option<RouteResult> {
        (path == "/api/ndi").then(|| {
            let request = loads_object(body)?;
            if let Some(why) = wbs_common::profile::refuse_transmit().filter(|_| crate::would_start(&request)) {
                return Ok(refused(&why));
            }
            crate::post(&request).map(|rack| json_reply(&rack))
        })
    }
}

/// Connects NDI to the host: the plugin, the signal path and the parameters. After 3 seconds, it starts the rack.
///
/// Why: the host calls this once at start. The rack needs the MXL (Media eXchange Layer) engine, which is not ready at once.
pub fn plug() {
    wbs_plugin::register(&NdiPlugin);
    wbs_plugin::path::provide(hop);
    wbs_plugin::shape::declare(&APP);
    wbs_plugin::params::declare(params());
    // The receivers make their flows, so the rack waits until the MXL engine runs.
    wbs_plugin::spawn_named("ndi-start", || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        crate::start();
    });
}

/// Gives the signal path of a receiver's flow (wbs_plugin::path): the NDI source that it takes. When the source is
/// one of this Tap's own transmitters, the hop also has that transmitter's input flow.
///
/// Why: the router shows where each flow comes from. For wbs-ndi-rx<n>, that is the NDI source. The input flow of
/// our own transmitter lets the loop guards (COMS.WBSps.ca#2) follow a loop out on an NDI transmitter and back on an
/// NDI receiver.
pub(crate) fn hop(flow: &str) -> Option<wbs_plugin::path::Hop> {
    use wbs_plugin::path::Hop;
    let number: usize = flow.strip_prefix("wbs-ndi-rx")?.parse().ok()?;
    let rack = crate::status();
    // A receiver that is not there (wbs-ndi-rx9) has no path: Value indexing gives Null, not None.
    let receiver = rack["rx"].get(number.checked_sub(1)?)?;
    let source = receiver["source"].as_str().unwrap_or("");
    let mut hop = Hop::new().origin(if source.is_empty() { "NDI: no source".to_string() } else { format!("NDI: {source}") });
    // The source is one of this Tap's own transmitters: the path goes on through that transmitter's input flow.
    if let Some(transmitter_index) = receiver_own_transmitter(&rack, number - 1) {
        hop = hop.flow(rack["tx"][transmitter_index]["src"].as_str().unwrap_or(""));
    }
    Some(hop.step(format!(
        "NDI RX {number}{}",
        if receiver["enable"].as_bool().unwrap_or(false) { "" } else { " (RECEIVE off: silence)" }
    )))
}

/// Gives the index of this Tap's transmitter that receiver `receiver_index` (0 … 3) takes, or None, from a GET /api/ndi
/// reply. The source's identity decides (`rx[receiver_index].sender`, NDI.WBSps.ca#5): our own IS-04 device id gives its
/// slot, another id gives None. Before the identity comes, or from a Tap without it, the source's name decides
/// (`own_transmitter`).
///
/// Why: the loop guards (COMS.WBSps.ca#2) must find our own transmitter by its id, not by a name that two machines
/// or a renamed transmitter can share.
pub(crate) fn receiver_own_transmitter(rack: &serde_json::Value, receiver_index: usize) -> Option<usize> {
    let receiver = &rack["rx"][receiver_index];
    if let Some(id) = receiver["sender"]["device_id"].as_str() {
        let transmitter = receiver["sender"]["tx"].as_u64()? as usize;
        return (id == crate::meta::device_id()).then(|| transmitter.checked_sub(1)).flatten().filter(|index| *index < crate::SLOTS);
    }
    own_transmitter(receiver["source"].as_str().unwrap_or(""), &wbs_sdp::host_name(), &transmitter_names(rack))
}

/// Gives the index of this Tap's transmitter that NDI source `source` is, or None. NDI names a source
/// "<MACHINE> (<name>)". The machine must be `host` (letters and digits only, case ignored: NDI writes it in
/// capitals) and the name must be one of `transmitter_names`.
///
/// Why: an NDI receiver that takes our own NDI transmitter gets that transmitter's flow back. The receiver's hop then
/// names that flow, so that the loop guards (COMS.WBSps.ca#2) see the loop. A source on another machine stays an origin.
pub(crate) fn own_transmitter(source: &str, host: &str, transmitter_names: &[&str]) -> Option<usize> {
    let (machine, rest) = source.split_once(" (")?;
    let name = rest.strip_suffix(')')?;
    let key = |text: &str| text.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    if key(machine).is_empty() || key(machine) != key(host) {
        return None;
    }
    transmitter_names.iter().position(|transmitter_name| *transmitter_name == name)
}

/// Gives the NDI names of the transmitters, in slot order, from a GET /api/ndi reply.
///
/// Why: `own_transmitter` finds our own transmitter among these names.
pub(crate) fn transmitter_names(rack: &serde_json::Value) -> Vec<&str> {
    rack["tx"].as_array().map(|transmitters| transmitters.iter().map(|transmitter| transmitter["name"].as_str().unwrap_or("")).collect()).unwrap_or_default()
}

/// Gives NDI's parameters (ndi/…) for the registry: 4 for each slot.
///
/// Why: IS-07, IS-12, the API (Application Programming Interface) card and LOGIC read and write the rack through these
/// parameters.
pub fn params() -> Vec<wbs_plugin::params::Parameter> {
    use wbs_plugin::params::Parameter;
    const MODULE: &str = "ndi";
    const ENDPOINT: &str = "/api/ndi";
    let mut parameters = Vec::new();
    for number in 1..=crate::SLOTS {
        let index = number - 1;
        parameters.push(Parameter::boolean(MODULE, format!("ndi/tx{number}/enable"), format!("NDI TX {number} · SEND")).read(ENDPOINT, format!("/tx/{index}/enable")).write(ENDPOINT, format!(r#"{{"tx": {{"n": {number}, "enable": $v}}}}"#)).on_air());
        parameters.push(Parameter::text(MODULE, format!("ndi/tx{number}/src"), format!("NDI TX {number} · INPUT")).read(ENDPOINT, format!("/tx/{index}/src")).write(ENDPOINT, format!(r#"{{"tx": {{"n": {number}, "src": $v}}}}"#)).on_air());
        parameters.push(Parameter::boolean(MODULE, format!("ndi/rx{number}/enable"), format!("NDI RX {number} · RECEIVE")).read(ENDPOINT, format!("/rx/{index}/enable")).write(ENDPOINT, format!(r#"{{"rx": {{"n": {number}, "enable": $v}}}}"#)));
        parameters.push(Parameter::text(MODULE, format!("ndi/rx{number}/source"), format!("NDI RX {number} · SOURCE")).read(ENDPOINT, format!("/rx/{index}/source")).write(ENDPOINT, format!(r#"{{"rx": {{"n": {number}, "source": $v}}}}"#)));
    }
    parameters
}

#[cfg(test)]
mod tests {
    /// Checks that only a source of this machine with a local transmitter's name is our own transmitter.
    #[test]
    fn own_transmitter_source() {
        let names = ["WBS NDI 1", "STN 1 OUT"];
        assert_eq!(super::own_transmitter("STUDIO-PC (STN 1 OUT)", "studio-pc", &names), Some(1));
        assert_eq!(super::own_transmitter("STUDIO-PC (WBS NDI 1)", "studio-pc", &names), Some(0));
        assert_eq!(super::own_transmitter("OTHER-PC (WBS NDI 1)", "studio-pc", &names), None, "another machine");
        assert_eq!(super::own_transmitter("STUDIO-PC (WBS NDI 9)", "studio-pc", &names), None, "no such transmitter");
        assert_eq!(super::own_transmitter("", "studio-pc", &names), None);
    }

    /// Checks that the source's identity decides before its name: our own device id gives its slot even under
    /// another name, another device id gives None even under our name, and no identity falls back to the name.
    #[test]
    fn own_transmitter_by_identity() {
        use serde_json::json;
        let host = wbs_sdp::host_name().to_ascii_uppercase();
        let own_id = crate::meta::device_id();
        let rack = |source: &str, sender: serde_json::Value| json!({"tx": [{"name": "WBS NDI 1"}, {"name": "STN 2"}], "rx": [{"source": source, "sender": sender}]});
        assert_eq!(super::receiver_own_transmitter(&rack("ELSEWHERE (RENAMED)", json!({"device_id": own_id, "tx": 2})), 0), Some(1));
        assert_eq!(super::receiver_own_transmitter(&rack(&format!("{host} (STN 2)"), json!({"device_id": "other", "tx": 2})), 0), None);
        assert_eq!(super::receiver_own_transmitter(&rack(&format!("{host} (STN 2)"), json!(null)), 0), Some(1));
        assert_eq!(super::receiver_own_transmitter(&rack("x", json!({"device_id": own_id, "tx": 9})), 0), None);
    }

    /// The path of a receiver follows its source (the SDP (Session Description Protocol) contract,
    /// host/tests/sdp_paths.rs): an NDI source added shows as the origin, our own transmitter as the source adds that
    /// transmitter's input flow, and the source taken leaves "NDI: no source". Why: the SDP and NMOS (Networked Media
    /// Open Specifications) print this path. Slot 4 only: other tests use slots 2-3.
    #[test]
    fn the_path_follows_its_source() {
        use wbs_plugin::path::Input;
        // A receiver that is not there has no path.
        assert!(super::hop("wbs-ndi-rx9").is_none());
        assert!(super::hop("wbs-ndi-rx0").is_none());
        use wbs_rackio::lock;
        let set = |source: &str, enable: bool| {
            let mut rack = lock(crate::state());
            rack.receivers[3].source = source.to_string();
            rack.receivers[3].enable = enable;
            rack.receivers[3].sender = None;
            rack.transmitters[3].flow = "wbs-test-ndi-mic".into();
        };
        set("", false);
        let empty = super::hop("wbs-ndi-rx4").expect("NDI makes wbs-ndi-rx4");
        assert_eq!(empty.inputs, vec![Input::Origin("NDI: no source".into())]);
        assert!(empty.steps[0].contains("RECEIVE off"));

        set("ELSEWHERE-PC (STUDIO A)", true);
        let fed = super::hop("wbs-ndi-rx4").unwrap();
        assert_eq!(fed.inputs, vec![Input::Origin("NDI: ELSEWHERE-PC (STUDIO A)".into())]);
        assert_eq!(fed.steps[0], "NDI RX 4");
        assert_ne!(fed, empty, "the hop must change when a source is added");

        let own = format!("{} ({})", wbs_sdp::host_name().to_ascii_uppercase(), lock(crate::state()).transmitters[3].name);
        set(&own, true);
        let back = super::hop("wbs-ndi-rx4").unwrap();
        assert_eq!(back.inputs, vec![Input::Origin(format!("NDI: {own}")), Input::Flow("wbs-test-ndi-mic".into())]);

        set("", true);
        let taken = super::hop("wbs-ndi-rx4").unwrap();
        assert_eq!(taken.inputs, vec![Input::Origin("NDI: no source".into())], "the source taken");
        assert_ne!(taken, fed);
        assert!(super::hop("wbs-other").is_none());
        set("", false);
        lock(crate::state()).transmitters[3].flow.clear();
    }

    /// Checks that each slot has four parameters.
    #[test]
    fn four_parameters_a_slot() {
        assert_eq!(super::params().len(), 4 * crate::SLOTS);
    }
}

/// The M776, as it declares itself (plugin/src/shape.rs): the flows of its NDI receivers (`wbs-ndi-rx<n>`).
///
/// Why: each application that makes MXL flows declares its name, model and domain (the SDP contract).
static APP: wbs_plugin::shape::App = wbs_plugin::shape::App {
    name: "NDI",
    model: "M776",
    domain: wbs_plugin::shape::Domain::Moip,
    flows: &["wbs-ndi-"],
};

#[cfg(test)]
mod shape_tests {
    /// Its flows are known by its application.
    #[test]
    fn it_declares_itself() {
        wbs_plugin::shape::declare(&super::APP);
        let application = wbs_plugin::shape::app_of(&crate::receiver_flow_id(3)).expect("an NDI receiver's flow");
        assert_eq!((application.name, application.domain), ("NDI", wbs_plugin::shape::Domain::Moip));
    }
}
