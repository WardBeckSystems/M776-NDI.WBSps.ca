// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The rack's settings in ndi.json, beside the Tap's log.
//!
//! Why a separate file: the file format is one job, apart from the API (lib.rs). lib.rs calls `save` after each
//! POST and `load` at start.
//!
//! The file holds only the settings: for each transmitter `enable`, `src` and `name`; for each receiver `enable`
//! and `source`.

use crate::{default_tx_name, st, SLOTS};
use serde_json::{json, Value};
use std::path::PathBuf;
use wbs_rackio::lock;

/// Gives the path of ndi.json: the folder of the Tap's log.
///
/// Why: the Tap keeps each plugin's settings beside its log.
fn file() -> PathBuf {
    wbs_log::log_path().with_file_name("ndi.json")
}

/// Writes the settings of the rack into ndi.json. An error goes into the log.
///
/// Why: the rack must come back as it was after a restart of the Tap.
pub(crate) fn save() {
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

/// Reads ndi.json into the rack's state. A missing or bad file changes nothing.
///
/// Why: `start` calls this before it starts the threads, so that the threads use the saved settings.
pub(crate) fn load() {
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
