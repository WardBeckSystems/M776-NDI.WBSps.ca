// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! NDI plugs in /api/ndi, its parameters and the signal path of its receivers' flows.

use wbs_plugin::reply::{loads_obj, refused};
use wbs_plugin::{json_reply, Plugin, RouteResult};

struct NdiPlugin;

impl Plugin for NdiPlugin {
    wbs_plugin::endpoints!();
    fn name(&self) -> &'static str {
        "ndi"
    }
    fn devices(&self) -> Vec<wbs_plugin::Device> {
        crate::devices()
    }
    fn get(&self, path: &str, _query: &str) -> Option<RouteResult> {
        (path == "/api/ndi").then(|| Ok(json_reply(&crate::status())))
    }
    fn post(&self, path: &str, body: &str) -> Option<RouteResult> {
        (path == "/api/ndi").then(|| {
            let d = loads_obj(body)?;
            if let Some(why) = wbs_common::profile::refuse_transmit().filter(|_| crate::would_start(&d)) {
                return Ok(refused(&why));
            }
            crate::post(&d).map(|v| json_reply(&v))
        })
    }
}

/// Plug NDI into the host.
pub fn plug() {
    wbs_plugin::register(&NdiPlugin);
    wbs_plugin::path::provide(hop);
    wbs_plugin::params::declare(params());
    // the receivers' flows once the MXL engine is up
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(3));
        crate::start();
    });
}

/// The signal path of a receiver's flow (wbs_plugin::path): the NDI source it takes.
fn hop(flow: &str) -> Option<wbs_plugin::path::Hop> {
    use wbs_plugin::path::Hop;
    let n: usize = flow.strip_prefix("wbs-ndi-rx")?.parse().ok()?;
    let st = crate::status();
    let r = &st["rx"][n.checked_sub(1)?];
    let src = r["source"].as_str().unwrap_or("");
    Some(Hop::new().origin(if src.is_empty() { "NDI: no source".to_string() } else { format!("NDI: {src}") }).step(format!(
        "NDI RX {n}{}",
        if r["enable"].as_bool().unwrap_or(false) { "" } else { " (RECEIVE off: silence)" }
    )))
}

/// NDI's parameters for the registry (IS-07, IS-12, the API card, LOGIC): ndi/….
pub fn params() -> Vec<wbs_plugin::params::Param> {
    use wbs_plugin::params::Param;
    const M: &str = "ndi";
    const A: &str = "/api/ndi";
    let mut v = Vec::new();
    for n in 1..=crate::SLOTS {
        let i = n - 1;
        v.push(Param::boolean(M, format!("ndi/tx{n}/enable"), format!("NDI TX {n} · SEND")).read(A, format!("/tx/{i}/enable")).write(A, format!(r#"{{"tx": {{"n": {n}, "enable": $v}}}}"#)).on_air());
        v.push(Param::text(M, format!("ndi/tx{n}/src"), format!("NDI TX {n} · INPUT")).read(A, format!("/tx/{i}/src")).write(A, format!(r#"{{"tx": {{"n": {n}, "src": $v}}}}"#)).on_air());
        v.push(Param::boolean(M, format!("ndi/rx{n}/enable"), format!("NDI RX {n} · RECEIVE")).read(A, format!("/rx/{i}/enable")).write(A, format!(r#"{{"rx": {{"n": {n}, "enable": $v}}}}"#)));
        v.push(Param::text(M, format!("ndi/rx{n}/source"), format!("NDI RX {n} · SOURCE")).read(A, format!("/rx/{i}/source")).write(A, format!(r#"{{"rx": {{"n": {n}, "source": $v}}}}"#)));
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn four_params_a_slot() {
        assert_eq!(super::params().len(), 4 * crate::SLOTS);
    }
}
