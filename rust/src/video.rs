// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The video of the receivers (WardBeckSystems/XTM.WBSps.ca#278): an outside gateway takes each receiver's NDI
//! (Network Device Interface) source into an MXL (Media eXchange Layer) video flow. The Tap only controls the gateway.
//!
//! Why a separate file: the M776 keeps its receivers audio only. The video is a job of another program, lm-mxl-ndi
//! (github.com/livemotionch/mxl-ndi), in its channel mode. This file talks to its HTTP (HyperText Transfer Protocol)
//! API (Application Programming Interface) and links none of its code.
//!
//! - While VIDEO and RECEIVE are on and SOURCE is set, the gateway's input channel `wbs-ndi-rx<n>` takes SOURCE.
//!   Otherwise that channel is disabled (the gateway then writes black), so a patched video flow stays.
//! - The video lamp is lit while the gateway's count of frames from the source went up in the last 1 second.
//! - The video is aligned with the audio by the sender's timestamps: when the audio path (receivers.rs) is slower than
//!   the video path (the gateway's `latency_ms`), the gateway delays the video by the difference.

use crate::{receiver_flow_id, receiver_label, state, SLOTS};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use wbs_rackio::lock;

/// The gateway's address when ndi.json has none. Why: 8240 is free on a Tap machine; lm-mxl-ndi's own default (8210)
/// is the port of the X763 intercom bridge. Start the gateway with `WEB_PORT=8240`.
pub(crate) const DEFAULT_GATEWAY: &str = "http://127.0.0.1:8240";

/// The step of the video delay, in milliseconds. Why: one frame at 50 frames each second.
const DELAY_STEP: i64 = 20;
/// The most video delay that the gateway takes, in milliseconds.
const MOST_DELAY: i64 = 1000;
/// The least time between two changes of one receiver's video delay. Why: each change holds or skips pictures.
const DELAY_SETTLE: Duration = Duration::from_secs(10);
/// The video lamp stays lit this long after the last new frame.
const PRESENT_FOR: Duration = Duration::from_secs(1);

/// What the gateway says about one receiver's video.
///
/// Why: GET /api/ndi gives it as `.rx[n].video`, and the face draws the video lamp and its screen from it.
#[derive(Default, Clone)]
pub(crate) struct Video {
    /// VIDEO: the user wants the video of SOURCE.
    pub(crate) enable: bool,
    /// The MXL video flow that the gateway writes ("" until the gateway has the channel).
    pub(crate) flow: String,
    width: u64,
    height: u64,
    /// The gateway's count of frames from the source, and when it last went up.
    frames: u64,
    last_frame: Option<Instant>,
    /// The delay that the gateway adds to the video, in milliseconds.
    delay_milliseconds: i64,
    delayed_at: Option<Instant>,
    error: String,
}

impl Video {
    /// Tells if a frame from the source came in the last second.
    fn present(&self) -> bool {
        self.last_frame.is_some_and(|last| last.elapsed() < PRESENT_FOR)
    }

    /// Gives the video as JSON (JavaScript Object Notation). Why: it is `.rx[n].video` of GET /api/ndi.
    pub(crate) fn json(&self) -> Value {
        json!({"enable": self.enable, "present": self.present(), "flow": self.flow, "width": self.width, "height": self.height, "delay_milliseconds": self.delay_milliseconds, "error": self.error})
    }
}

/// Gives the gateway's address as it is kept: without the last "/". "" means no gateway.
///
/// Why: POST /api/ndi and ndi.json take only an `http://` address.
pub(crate) fn gateway_address(text: &str) -> Result<String, String> {
    let address = text.trim().trim_end_matches('/');
    if address.is_empty() || address.strip_prefix("http://").is_some_and(|host| !host.is_empty()) {
        Ok(address.to_string())
    } else {
        Err("video_gateway must be an http:// address, or \"\" for none".into())
    }
}

/// Gives the video delay that lines the video up with the audio, or None when the delay must stay as it is.
///
/// `audio` and `video` are the two paths' times from the sender's timestamp, `current` is the delay now, all in
/// milliseconds. Video that is already later than the audio gets no delay. A difference of one step is left alone.
fn aligned_delay(audio: f64, video: f64, current: i64) -> Option<i64> {
    let target = (((audio - video) / DELAY_STEP as f64).round() as i64 * DELAY_STEP).clamp(0, MOST_DELAY);
    ((target - current).abs() > DELAY_STEP).then_some(target)
}

/// One request to the gateway. Gives the reply as JSON (null for an empty reply), or why it failed.
fn request(method: &str, address: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let request = ureq::request(method, &format!("{address}{path}")).timeout(Duration::from_secs(2));
    let reply = match body {
        Some(body) => request.set("Content-Type", "application/json").send_string(&body.to_string()),
        None => request.call(),
    };
    match reply {
        Ok(reply) => Ok(reply.into_string().ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null)),
        Err(ureq::Error::Status(code, reply)) => {
            let said = reply.into_string().ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
            Err(format!("gateway {code}: {}", said.as_ref().and_then(|value| value["error"].as_str()).unwrap_or("refused")))
        }
        Err(_) => Err(format!("no video gateway at {address}")),
    }
}

/// Makes the gateway's channels agree with the four receivers and reads their state back.
///
/// Why: the settings live in the Tap. A gateway that starts again, or later than the Tap, gets them on the next pass.
pub(crate) fn pass() -> Result<(), String> {
    let (address, wanted) = {
        let rack = lock(state());
        let wanted: Vec<(Option<String>, bool)> = rack.receivers.iter().map(|receiver| {
            let source = (receiver.video.enable && receiver.enable && !receiver.source.is_empty()).then(|| receiver.source.clone());
            (source, receiver.video.enable)
        }).collect();
        (rack.video_gateway.clone(), wanted)
    };
    let outcome = if address.is_empty() { Err("no video gateway is set".into()) } else { agree(&address, &wanted) };
    let mut rack = lock(state());
    rack.video_gateway_error = outcome.as_ref().err().cloned().unwrap_or_default();
    if let Err(reason) = &outcome {
        for receiver in rack.receivers.iter_mut() {
            receiver.video.last_frame = None;
            receiver.video.error = if receiver.video.enable { reason.clone() } else { String::new() };
        }
    }
    outcome
}

/// The work of `pass` at the gateway `address`. `wanted` holds, for each receiver, the source whose video it takes
/// (None: none) and whether VIDEO is on.
fn agree(address: &str, wanted: &[(Option<String>, bool)]) -> Result<(), String> {
    let channels = request("GET", address, "/api/v1/channels", None)?;
    let channels = channels.as_array().ok_or("the video gateway's channel list is not a list")?;
    let status = request("GET", address, "/api/status", None)?;
    for (index, (source, enable)) in wanted.iter().enumerate().take(SLOTS) {
        let id = receiver_flow_id(index + 1);
        let channel = channels.iter().find(|channel| channel["id"] == id.as_str());
        let body = |source: &str, enabled: bool| json!({"id": id, "label": receiver_label(index + 1), "direction": "input", "enabled": enabled, "ndi": {"source": source}});
        let changed = match (source, channel) {
            (Some(source), None) => request("POST", address, "/api/v1/channels", Some(body(source, true))).map(drop),
            (Some(source), Some(channel)) if channel["ndi"]["source"] != source.as_str() || channel["enabled"] != true => {
                request("PUT", address, &format!("/api/v1/channels/{id}"), Some(body(source, true))).map(drop)
            }
            (None, Some(channel)) if channel["enabled"] == true => {
                let source = channel["ndi"]["source"].as_str().unwrap_or_default();
                request("PUT", address, &format!("/api/v1/channels/{id}"), Some(body(source, false))).map(drop)
            }
            _ => Ok(()),
        };
        let input = status["inputs"].as_array().and_then(|inputs| inputs.iter().find(|input| input["id"] == id.as_str()));
        let delay = align(address, &id, index, source.is_some(), input);
        let mut rack = lock(state());
        let video = &mut rack.receivers[index].video;
        let text = |value: Option<&Value>| value.and_then(Value::as_str).unwrap_or_default().to_string();
        let number = |name: &str| input.and_then(|input| input[name].as_u64()).unwrap_or(0);
        video.flow = text(input.map(|input| &input["video_flow"]));
        video.width = number("width");
        video.height = number("height");
        let frames = number("frames_received");
        if source.is_none() {
            video.last_frame = None;
        } else if frames > video.frames {
            video.last_frame = Some(Instant::now());
        }
        video.frames = frames;
        if let Some(delay) = delay {
            video.delay_milliseconds = delay;
            video.delayed_at = Some(Instant::now());
        }
        video.error = if *enable { changed.err().unwrap_or_else(|| text(input.map(|input| &input["error"]))) } else { String::new() };
    }
    Ok(())
}

/// Sets the video delay of receiver `index` when the audio path and the video path differ. Gives the new delay when the
/// gateway took it.
///
/// Why: the audio stays as built, so the video is the path that moves.
fn align(address: &str, id: &str, index: usize, wanted: bool, input: Option<&Value>) -> Option<i64> {
    let (audio, current) = {
        let rack = lock(state());
        let receiver = &rack.receivers[index];
        let settled = receiver.video.delayed_at.is_none_or(|at| at.elapsed() >= DELAY_SETTLE);
        (receiver.audio_latency_milliseconds.filter(|_| wanted && settled)?, receiver.video.delay_milliseconds)
    };
    let video = input?["latency_ms"].as_f64()?;
    let delay = aligned_delay(audio, video, current)?;
    request("PUT", address, &format!("/api/v1/av/{id}"), Some(json!({"video_delay_ms": delay, "audio_delay_ms": 0}))).ok()?;
    Some(delay)
}

/// Starts the thread that runs `pass`: each 500 milliseconds while a receiver has VIDEO on, else each 5 seconds.
///
/// Why: the lamp needs a fresh count of frames. With all VIDEO off, the slow pass disables a channel that was left on,
/// also after a restart of the gateway.
pub(crate) fn run() {
    std::thread::Builder::new().name("ndi-video".into()).spawn(|| {
        let mut passed: Option<Instant> = None;
        let mut was_wanted = false;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if wbs_common::is_shutting_down() {
                return;
            }
            let wanted = lock(state()).receivers.iter().any(|receiver| receiver.video.enable);
            if wanted || was_wanted || passed.is_none_or(|at| at.elapsed() >= Duration::from_secs(5)) {
                passed = Some(Instant::now());
                was_wanted = wanted;
                // The reason of a failure is in GET /api/ndi; a log line each pass would fill the log.
                let _ = pass();
            }
        }
    }).ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Checks that only a late audio path delays the video, in whole steps, and that one step is left alone.
    #[test]
    fn the_video_waits_for_the_audio() {
        assert_eq!(aligned_delay(130.0, 55.0, 0), Some(80));
        assert_eq!(aligned_delay(130.0, 55.0, 80), None);
        assert_eq!(aligned_delay(130.0, 55.0, 60), None);
        assert_eq!(aligned_delay(40.0, 90.0, 80), Some(0));
        assert_eq!(aligned_delay(40.0, 90.0, 0), None);
        assert_eq!(aligned_delay(5000.0, 0.0, 0), Some(MOST_DELAY));
    }

    #[test]
    fn a_gateway_address_is_http() {
        assert_eq!(gateway_address(" http://studio:8240/ ").as_deref(), Ok("http://studio:8240"));
        assert_eq!(gateway_address("").as_deref(), Ok(""));
        assert!(gateway_address("https://studio").is_err());
        assert!(gateway_address("http://").is_err());
    }

    /// A mock gateway that answers like lm-mxl-ndi: it keeps the channels, counts a frame on each status read, and
    /// records each change.
    fn mock_gateway() -> (String, Arc<Mutex<Vec<String>>>) {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let address = format!("http://127.0.0.1:{}", server.server_addr().to_ip().unwrap().port());
        let changes = Arc::new(Mutex::new(Vec::new()));
        let seen = changes.clone();
        std::thread::spawn(move || {
            let mut channels: Vec<Value> = Vec::new();
            let mut frames = 0;
            for mut incoming in server.incoming_requests() {
                let mut body = String::new();
                incoming.as_reader().read_to_string(&mut body).unwrap();
                let (method, path) = (incoming.method().to_string(), incoming.url().to_string());
                if method != "GET" {
                    seen.lock().unwrap().push(format!("{method} {path} {body}"));
                }
                let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let reply = match (method.as_str(), path.as_str()) {
                    ("GET", "/api/v1/channels") => Value::Array(channels.clone()),
                    ("GET", "/api/status") => {
                        frames += 1;
                        json!({"inputs": channels.iter().map(|channel| json!({"id": channel["id"], "video_flow": "video-flow-1", "width": 1920, "height": 1080, "frames_received": frames, "latency_ms": 50.0, "error": null})).collect::<Vec<_>>()})
                    }
                    ("POST", _) => {
                        channels.push(body.clone());
                        body
                    }
                    ("PUT", path) if path.starts_with("/api/v1/channels/") => {
                        channels.retain(|channel| channel["id"] != body["id"]);
                        channels.push(body.clone());
                        body
                    }
                    _ => json!({}),
                };
                incoming.respond(tiny_http::Response::from_string(reply.to_string())).unwrap();
            }
        });
        (address, changes)
    }

    /// Checks the whole job on receiver 3 against the mock: the channel is made with SOURCE, the frames light the lamp,
    /// the video is delayed to the audio, and VIDEO off disables the channel.
    #[test]
    fn video_follows_receive_and_the_lamp_follows_the_frames() {
        let (address, changes) = mock_gateway();
        // As the face sends them.
        let post = |body: Value| crate::post(body.as_object().unwrap()).unwrap();
        post(json!({"video_gateway": format!("{address}/")}));
        let reply = post(json!({"rx": {"n": 3, "enable": true, "source": "STUDIO (CAMERA 1)", "video": true}}));
        assert_eq!(reply["video_gateway"]["url"], address.as_str());
        assert_eq!(reply["rx"][2]["video"]["enable"], true);
        let saved = std::fs::read_to_string(wbs_log::log_path().with_file_name("ndi.json")).unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!((&saved["rx"][2]["video"], &saved["video_gateway"]), (&json!(true), &json!(address)));
        lock(state()).receivers[2].audio_latency_milliseconds = Some(150.0);
        pass().unwrap();
        pass().unwrap();
        let video = lock(state()).receivers[2].video.json();
        assert_eq!(video, json!({"enable": true, "present": true, "flow": "video-flow-1", "width": 1920, "height": 1080, "delay_milliseconds": 100, "error": ""}));
        post(json!({"rx": {"n": 3, "video": false}}));
        pass().unwrap();
        assert_eq!(lock(state()).receivers[2].video.json()["present"], false);
        let changes = changes.lock().unwrap();
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert!(changes[0].starts_with("POST /api/v1/channels ") && changes[0].contains("STUDIO (CAMERA 1)") && changes[0].contains("wbs-ndi-rx3"));
        assert!(changes[1].starts_with("PUT /api/v1/av/wbs-ndi-rx3 ") && changes[1].contains("\"video_delay_ms\":100"));
        assert!(changes[2].starts_with("PUT /api/v1/channels/wbs-ndi-rx3 ") && changes[2].contains("\"enabled\":false"));
        drop(changes);
        let mut rack = lock(state());
        rack.receivers[2] = Default::default();
        rack.video_gateway.clear();
    }

    /// Runs the whole job against a running lm-mxl-ndi and a real NDI source, then turns VIDEO off again. The gateway
    /// runs in channel mode; WBS_NDI_GATEWAY is its address and WBS_NDI_SOURCE the source's full name.
    #[test]
    #[ignore = "needs a running lm-mxl-ndi, the NDI runtime and an NDI source"]
    fn real_gateway_takes_the_picture() {
        let address = std::env::var("WBS_NDI_GATEWAY").expect("WBS_NDI_GATEWAY");
        let source = std::env::var("WBS_NDI_SOURCE").expect("WBS_NDI_SOURCE");
        // The audio time comes from the source's real timestamps, as the receiver thread measures it.
        let receiver = crate::ndi::Receiver::new(&source, "WBS NDI video test").expect("an NDI receiver");
        let started = Instant::now();
        let mut audio = crate::ndi::Audio::default();
        let audio_latency = loop {
            if let Ok(Some(crate::ndi::Frame::Audio)) = receiver.capture(100, &mut audio) {
                if let Some(latency) = crate::receivers::audio_latency(audio.timestamp, std::time::SystemTime::now(), 80.0) {
                    if started.elapsed() > Duration::from_secs(2) {
                        break latency;
                    }
                }
            }
            assert!(started.elapsed() < Duration::from_secs(15), "no audio from {source}");
        };
        {
            let mut rack = lock(state());
            rack.video_gateway = address;
            let slot = &mut rack.receivers[2];
            slot.enable = true;
            slot.source = source;
            slot.video.enable = true;
            slot.audio_latency_milliseconds = Some(audio_latency);
        }
        for _ in 0..16 {
            pass().unwrap();
            std::thread::sleep(Duration::from_millis(500));
        }
        let video = lock(state()).receivers[2].video.json();
        eprintln!("audio time {audio_latency:.1} ms; video {video}");
        assert_eq!(video["present"], true, "{video}");
        assert!(video["width"].as_u64() > Some(0) && video["flow"] != "", "{video}");
        lock(state()).receivers[2].video.enable = false;
        pass().unwrap();
        pass().unwrap();
        assert_eq!(lock(state()).receivers[2].video.json()["present"], false);
    }
}
