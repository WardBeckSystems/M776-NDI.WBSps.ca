// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The blocks of a receiver in a run that is the same each time, compared with `tests/golden/recorded-receiver.json`, the
//! proof that a warm pass allocates nothing and opens no file (WardBeckSystems/WBSps.ca-Site-building-tools#64), and what
//! comes later. No NDI (Network Device Interface) runtime: the source is one of the test.
//!
//! Each test runs in a process of its own (`in_its_own_process`), because the state and the flows are one for the process.
//! The test gives the clock (wbs-pass-proof `TestClock`). A meant change of the sound: `WBS_GOLDEN_BLESS=1 cargo test -p
//! wbs-ndi recorded`, then commit the files. The whole recording: `WBS_RECORD_FOLDER=<folder>`.

use super::*;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use wbs_pass_proof::{watch, Counting, Found, Recording, TestClock};

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The time between two passes that write.
pub(crate) const STEP: Duration = Duration::from_millis(5);
/// The slot of the test.
const INDEX: usize = 2;

/// Set in the process that `in_its_own_process` starts.
const CHILD: &str = "WBS_NDI_RECORDING_TEST_CHILD";

/// Runs `body` in a new process of this test program that runs the test `name` (its whole path) only, with a folder of its own
/// for its rings and its settings.
pub(crate) fn in_its_own_process(name: &str, body: fn()) {
    if std::env::var_os(CHILD).is_some() {
        return body();
    }
    let folder = std::env::temp_dir().join(format!("wbs-ndi-recording-{}-{}", std::process::id(), name.rsplit(':').next().unwrap_or("")));
    std::fs::create_dir_all(&folder).expect("a folder");
    let output = std::process::Command::new(std::env::current_exe().expect("this test program"))
        .args(["--exact", name, "--nocapture"])
        .env(CHILD, "1")
        .env("WBS_SHM_BASE", &folder)
        .env("HOME", &folder)
        .env("XDG_STATE_HOME", &folder)
        .env("XDG_CONFIG_HOME", &folder)
        .output()
        .expect("the child process runs");
    let _ = std::fs::remove_dir_all(&folder);
    let text = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success() && text.contains("1 passed"), "{text}");
    text.lines().filter(|line| line.starts_with("MEASURED")).for_each(|line| println!("{line}"));
}

/// Writes the whole recording into `WBS_RECORD_FOLDER`, when it is set, as `name`.
pub(crate) fn write_recording(recording: &Recording, name: &str) {
    if let Some(folder) = std::env::var_os("WBS_RECORD_FOLDER") {
        std::env::set_var("WBS_RECORD_FILE", std::path::Path::new(&folder).join(name));
        recording.write_file();
    }
}

/// What the network of the test has for the receiver.
#[derive(Default)]
struct Network {
    frames: VecDeque<ndi::Audio>,
    /// The frames that the receiver has copied. Why kept: the memory of the test must not go in a pass.
    copied: Vec<ndi::Audio>,
    is_lost: bool,
    /// The source that a control tool set.
    change: Option<String>,
    /// How many receivers were made and let go, and each source that one was connected to.
    made: usize,
    gone: usize,
    connected: Vec<String>,
}
static NETWORK: Mutex<Network> = Mutex::new(Network { frames: VecDeque::new(), copied: Vec::new(), is_lost: false, change: None, made: 0, gone: 0, connected: Vec::new() });

/// An NDI receiver of the test.
pub(crate) struct TestReceiver;

impl TestReceiver {
    pub(crate) fn new(source: &str, _name: &str) -> Option<TestReceiver> {
        let mut network = lock(&NETWORK);
        network.made += 1;
        network.connected.push(source.into());
        Some(TestReceiver)
    }
}

impl Drop for TestReceiver {
    fn drop(&mut self) {
        lock(&NETWORK).gone += 1;
    }
}

impl Input for TestReceiver {
    fn source_change(&self) -> Option<String> {
        lock(&NETWORK).change.take()
    }
    fn connect(&self, source: &str) {
        lock(&NETWORK).connected.push(source.into());
    }
    fn capture(&self, _timeout_milliseconds: u32, audio: &mut ndi::Audio) -> Result<Option<ndi::Frame>, ndi::Lost> {
        let mut network = lock(&NETWORK);
        if std::mem::take(&mut network.is_lost) {
            return Err(ndi::Lost);
        }
        let Some(frame) = network.frames.pop_front() else { return Ok(None) };
        (audio.rate, audio.timestamp) = (frame.rate, frame.timestamp);
        audio.channels.clone_from(&frame.channels);
        network.copied.push(frame);
        Ok(Some(ndi::Frame::Audio))
    }
    fn advertise(&mut self) -> bool {
        false
    }
    fn connections(&self) -> i32 {
        1
    }
    fn set_tally(&self, _tally: ndi::Tally) -> bool {
        true
    }
}

/// Drives a receiver: before each pass it calls `step` with the number of the pass and what the pass before it did, until
/// `step` gives false. One look of the opener thread follows each pass.
fn drive(step: &mut dyn FnMut(usize, Found) -> bool) {
    let exchange = Arc::new(Mutex::new(Exchange::new()));
    let open: crate::clerk::Open<TestReceiver> = |source, name| TestReceiver::new(source, name).ok_or_else(String::new);
    let mut clerk = ReceiverClerk::new(INDEX, &exchange, open, || false, TestClock::now);
    let mut taker = Taker::new(INDEX, Clocks { now: TestClock::now, media_now: TestClock::media_now }, Opener::new(0), &exchange);
    let mut found = Found::NOTHING;
    for pass in 0.. {
        if !step(pass, found) {
            return;
        }
        found = watch(|| {
            taker.pass();
        });
        taker.opener.desk().look(TestClock::now(), &mut clerk);
    }
}

/// The source of the test: frames of 10 milliseconds of noise that come early and late, and the recording.
struct Studio {
    recording: Recording,
    steps: usize,
    noise: u64,
    channel_count: usize,
    rate: u32,
    is_on: bool,
}

/// The passes for each step of the clock. In the first the clock has moved; the next stand still.
const PASSES: usize = 4;

impl Studio {
    fn new() -> Studio {
        TestClock::start_again();
        Studio { recording: Recording::new("wbs-ndi-rx"), steps: 0, noise: 7, channel_count: 2, rate: 48_000, is_on: false }
    }

    /// Takes what the last pass wrote and moves the clock. In the pass after that, one or two frames come in, some late: the
    /// clock stands still then. Gives the number of the step when it is a new one.
    fn step(&mut self, pass: usize) -> Option<usize> {
        self.recording.take();
        self.recording.follow();
        match pass % PASSES {
            0 => {
                TestClock::advance(STEP);
                self.steps += 1;
                Some(self.steps)
            }
            1 if self.is_on => {
                let frames = match self.steps % 12 {
                    2 | 4 | 6 | 10 => 1,
                    8 => 0, // late: with the one of step 11
                    11 => 2,
                    _ => 0,
                };
                (0..frames).for_each(|_| self.send());
                None
            }
            _ => None,
        }
    }

    fn send(&mut self) {
        let channels = (0..self.channel_count).map(|_| (0..self.rate as usize / 100).map(|_| self.sample()).collect()).collect();
        lock(&NETWORK).frames.push_back(ndi::Audio { rate: self.rate, timestamp: ndi::TIMESTAMP_UNKNOWN, channels });
    }

    /// One sample of noise (xorshift), the same in each run.
    fn sample(&mut self) -> f64 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 7;
        self.noise ^= self.noise << 17;
        ((self.noise >> 32) as f64 / f64::from(u32::MAX) - 0.5) * 0.4
    }
}

/// Sets SOURCE and RECEIVE as the face does.
fn receive(source: &str) {
    let mut rack = lock(state());
    take_source(&mut rack.receivers[INDEX], source);
}

/// What the state tells of the receiver.
fn told() -> Value {
    let status = crate::status();
    let receiver = &status["rx"][INDEX];
    json!({"source": receiver["source"], "channels": receiver["channels"], "rate": receiver["rate"], "slips": receiver["slips"], "buffer": receiver["buffer_ms"], "dbfs": receiver["dbfs"], "error": receiver["error"], "connections": receiver["connections"]})
}

#[test]
fn the_recorded_blocks_of_a_receiver_are_the_same() {
    in_its_own_process("receivers::receiver_tests::the_recorded_blocks_of_a_receiver_are_the_same", || {
        let mut studio = Studio::new();
        let mut results = Map::new();
        drive(&mut |pass, _| {
            let Some(step) = studio.step(pass) else { return true };
            match step {
                110 => {
                    receive("ELSEWHERE (ONE)");
                    studio.is_on = true;
                }
                300 => studio.is_on = false, // the source rests
                350 => studio.is_on = true,
                450 => receive("ELSEWHERE (TWO)"),
                600 => studio.channel_count = 6, // another width
                800 => (studio.channel_count, studio.rate) = (2, 44_100),
                1000 => lock(&NETWORK).is_lost = true,
                1300 => {
                    receive("");
                    studio.is_on = false;
                }
                _ => {}
            }
            if step % 100 == 99 {
                results.insert(format!("{step:04}"), json!({"flows": studio.recording.digests(), "told": told()}));
            }
            step < 1400
        });
        write_recording(&studio.recording, "receiver");
        let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/recorded-receiver.json");
        Recording::check(&golden, &Value::Object(results));
    });
}

/// With no source, while it receives, and also in the passes that look and count, each second. The first frame of a size
/// gets its room in the pass that takes it (ndi.rs `read_planar`); the next go into the same room.
#[test]
fn a_warm_pass_of_a_receiver_allocates_nothing_and_opens_no_file() {
    in_its_own_process("receivers::receiver_tests::a_warm_pass_of_a_receiver_allocates_nothing_and_opens_no_file", || {
        let mut studio = Studio::new();
        {
            let mut network = lock(&NETWORK);
            network.frames.reserve(8);
            network.copied.reserve(8);
        }
        drive(&mut |pass, found| {
            lock(&NETWORK).copied.clear();
            // Step 102 has the first frame.
            if studio.steps > 20 && !(100..=102).contains(&studio.steps) {
                assert_eq!(found, Found::NOTHING, "step {}, pass {pass}", studio.steps);
            }
            if studio.step(pass) == Some(100) {
                receive("ELSEWHERE (ONE)");
                studio.is_on = true;
            }
            studio.steps < 1000
        });
    });
}

/// A frame of another width changes the flow after one look of the opener thread. A pick of a control tool goes into SOURCE and
/// is saved. A receiver that nobody needs is let go.
#[test]
fn what_the_opener_thread_does_comes_with_the_next_pass() {
    in_its_own_process("receivers::receiver_tests::what_the_opener_thread_does_comes_with_the_next_pass", || {
        let mut studio = Studio::new();
        receive("ELSEWHERE (ONE)");
        let width = || wbs_mxl::engine().flow(&receiver_flow_id(INDEX + 1)).expect("the flow").channel_count;
        let settings = || std::fs::read_to_string(wbs_log::log_path().with_file_name("ndi.json")).unwrap_or_default();
        drive(&mut |pass, _| {
            match studio.step(pass) {
                Some(10) => {
                    assert_eq!((lock(&NETWORK).made, width()), (1, 2));
                    studio.channel_count = 6;
                    studio.is_on = true;
                }
                Some(16) => assert_eq!(width(), 6),
                Some(20) => {
                    studio.is_on = false;
                    lock(&NETWORK).change = Some("ELSEWHERE (TWO)".into());
                }
                Some(21) => {
                    assert_eq!(told()["source"], "ELSEWHERE (TWO)");
                    assert!(settings().contains("ELSEWHERE (TWO)"));
                    assert_eq!(lock(&NETWORK).connected, ["ELSEWHERE (ONE)"], "the change is already made in the SDK");
                    receive("");
                }
                Some(23) => {
                    let network = lock(&NETWORK);
                    assert_eq!((network.made, network.gone, network.connected.last().map(String::as_str)), (1, 1, Some("")));
                }
                _ => {}
            }
            studio.steps < 23
        });
    });
}

/// A lost connection is told, and the receiver is made again, at most once a second.
#[test]
fn a_lost_receiver_is_made_again() {
    in_its_own_process("receivers::receiver_tests::a_lost_receiver_is_made_again", || {
        let mut studio = Studio::new();
        receive("ELSEWHERE (ONE)");
        drive(&mut |pass, _| {
            match studio.step(pass) {
                Some(20) => lock(&NETWORK).is_lost = true,
                Some(21) => assert_eq!((told()["error"].as_str(), lock(&NETWORK).made), (Some("\"ELSEWHERE (ONE)\": connection lost"), 1)),
                Some(402) => assert_eq!((told()["error"].as_str(), lock(&NETWORK).made), (Some(""), 2)),
                _ => {}
            }
            studio.steps < 402
        });
    });
}
