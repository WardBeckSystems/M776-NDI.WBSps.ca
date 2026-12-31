// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The binding to the NDI® runtime: the finder, the audio receiver and the audio sender, their tally, the
//! sender's connection metadata (its identity, meta.rs), and the receiver advertiser.
//!
//! Why a separate file: this is the only file that calls the NDI (Network Device Interface) SDK (Software Development
//! Kit). The Tap loads the runtime at run time. It never links it and this repository never ships it. No SDK file is in
//! this repository. The user installs the NDI runtime or
//! SDK, which has its own licence. lib.rs, transmitters.rs and receivers.rs use this file.
//!
//! The structures are the SDK's C layouts (Processing.NDI.structs.h, .Find.h, .Recv.h, .Send.h of SDK v5 / v6).
//! A test checks their sizes and offsets.
//!
//! The receiver advertiser (Processing.NDI.RecvAdvertiser.h) lists a receiver on the NDI Discovery Server, so that
//! NDI control tools can see it and connect it to a source (NDI.WBSps.ca#8). It is part of the standard SDK, not only
//! of the Advanced SDK (NDI's own documentation, "NDI Recv Discovery, Monitor, and Control"). Runtimes older than
//! NDI 6.2 do not have it: then the receivers work as before and are not advertised.
//!
//! The Tap looks for the library in this order. The first library found is used:
//! - WBS_NDI_LIB: a full path (an override).
//! - $NDI_RUNTIME_DIR_V6, then $NDI_RUNTIME_DIR_V5: the variable of the runtime installers (Windows, and the Linux SDK).
//! - Linux: libndi.so.6, libndi.so.5, libndi.so (the loader's path, /usr/local/lib, /usr/lib/x86_64-linux-gnu,
//!   /opt/ndi/lib, the SDK's lib/x86_64-linux-gnu in $HOME).
//!
//! A failed load tries again after 30 seconds, so a runtime installed while the Tap runs is found without a restart.
//! - macOS: /usr/local/lib/libndi.dylib, /Library/NDI SDK for Apple/lib/macOS/libndi.dylib.
//! - Windows: Processing.NDI.Lib.x64.dll.
//!
//! NDI® is a registered trademark of Vizrt NDI AB.

use crate::retry::Retry;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::Mutex;
use std::time::Duration;
use wbs_rackio::lock;

/// An instance handle that the SDK gives (a finder, a receiver or a sender).
///
/// Why: the SDK's calls take this opaque pointer. The wrappers below own one each.
pub type Instance = *mut c_void;

/// NDIlib_source_t: the name and the address of one NDI source.
///
/// Why: the finder gives a list of these, and a receiver connects to one.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    pub p_ndi_name: *const c_char,
    pub p_url_address: *const c_char,
}

/// NDIlib_find_create_t: the settings of a finder.
///
/// Why: `Finder::new` gives these to NDIlib_find_create_v2.
#[repr(C)]
pub struct FindCreate {
    pub show_local_sources: bool,
    pub p_groups: *const c_char,
    pub p_extra_ips: *const c_char,
}

/// NDIlib_recv_create_v3_t: the settings of a receiver.
///
/// Why: `Receiver::new` gives these to NDIlib_recv_create_v3. It asks for audio only.
#[repr(C)]
pub struct ReceiveCreateV3 {
    pub source_to_connect_to: Source,
    pub color_format: i32,
    pub bandwidth: i32,
    pub allow_video_fields: bool,
    pub p_ndi_recv_name: *const c_char,
}

/// NDIlib_send_create_t: the settings of a sender.
///
/// Why: `Sender::new` gives these to NDIlib_send_create.
#[repr(C)]
pub struct SendCreate {
    pub p_ndi_name: *const c_char,
    pub p_groups: *const c_char,
    pub clock_video: bool,
    pub clock_audio: bool,
}

/// NDIlib_audio_frame_v3_t: one frame of audio.
///
/// Why: the receiver gets audio in this frame, and the sender sends audio in this frame.
#[repr(C)]
pub struct AudioFrameV3 {
    pub sample_rate: i32,
    pub no_channels: i32,
    pub no_samples: i32,
    pub timecode: i64,
    pub fourcc: u32,
    pub p_data: *mut u8,
    /// In the SDK, this is a union: channel_stride_in_bytes (planar float) or data_size_in_bytes (compressed).
    pub channel_stride_in_bytes: i32,
    pub p_metadata: *const c_char,
    pub timestamp: i64,
}

/// NDIlib_metadata_frame_t: one XML (eXtensible Markup Language) text.
///
/// Why: a sender gives its identity to each receiver that connects in these frames (NDI.WBSps.ca#5), and a receiver
/// gets them from `capture`.
#[repr(C)]
pub struct MetadataFrame {
    /// The length of the text in bytes with its NUL (0: the SDK counts it).
    pub length: i32,
    pub timecode: i64,
    pub p_data: *mut c_char,
}

/// NDIlib_tally_t: the tally of a source: on program (red), on preview (green).
///
/// Why: a sender reads the tally that its receivers send (NDI Studio Monitor, a vision mixer), and a receiver sends
/// its own tally upstream (NDI.WBSps.ca#4).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    pub on_program: bool,
    pub on_preview: bool,
}

impl Default for AudioFrameV3 {
    /// Gives an empty frame: all numbers 0, all pointers null.
    ///
    /// Why: `capture` gives an empty frame to the SDK, which fills it.
    fn default() -> Self {
        AudioFrameV3 {
            sample_rate: 0,
            no_channels: 0,
            no_samples: 0,
            timecode: 0,
            fourcc: 0,
            p_data: std::ptr::null_mut(),
            channel_stride_in_bytes: 0,
            p_metadata: std::ptr::null(),
            timestamp: 0,
        }
    }
}

/// NDI_LIB_FOURCC('F','L','T','p'): planar 32-bit float.
///
/// Why: this is the only uncompressed audio format that the SDK gives. The crate reads and sends only this format.
pub const FOURCC_FLTP: u32 = (b'F' as u32) | (b'L' as u32) << 8 | (b'T' as u32) << 16 | (b'p' as u32) << 24;
/// The gain from an NDI sample to an MXL (Media eXchange Layer) sample: 0.1 (−20 decibels). A sender multiplies by 10
/// (+20 decibels).
///
/// Why: in NDI, float 1.0 is +4 dBu, with 20 decibels of headroom above it (the SDK's documented level). The MXL pool
/// uses SMPTE (Society of Motion Picture and Television Engineers) RP 155: +4 dBu = −20 dBFS (0.1). This gain keeps the same level in dBu on both sides.
pub const NDI_TO_MXL: f32 = 0.1;
/// NDIlib_recv_bandwidth_audio_only. Why: the receivers ask for audio only, so that no video uses the network.
pub const BANDWIDTH_AUDIO_ONLY: i32 = 10;
/// NDIlib_recv_color_format_fastest. Why: the SDK needs a colour format, but the receivers ask for no video.
pub const COLOR_FASTEST: i32 = 100;
/// NDIlib_send_timecode_synthesize. Why: the SDK makes the timecode of each sent frame.
pub const TIMECODE_SYNTHESIZE: i64 = i64::MAX;
/// NDIlib_frame_type_audio. Why: `capture` reads a frame only when the SDK gives this type.
pub const FRAME_AUDIO: i32 = 2;
/// NDIlib_frame_type_metadata. Why: `capture` gives the text of a metadata frame (the sender's identity).
pub const FRAME_METADATA: i32 = 3;
/// NDIlib_frame_type_error. Why: this type tells `capture` that the connection is lost.
pub const FRAME_ERROR: i32 = 4;

/// The loaded runtime: its path and the SDK calls that this crate uses, found once.
///
/// Why: the Tap loads the runtime at run time, so each call is a function pointer from the library.
pub struct Ndi {
    pub path: String,
    _library: libloading::Library,
    initialize: unsafe extern "C" fn() -> bool,
    version: unsafe extern "C" fn() -> *const c_char,
    find_create_v2: unsafe extern "C" fn(*const FindCreate) -> Instance,
    find_destroy: unsafe extern "C" fn(Instance),
    find_get_current_sources: unsafe extern "C" fn(Instance, *mut u32) -> *const Source,
    recv_create_v3: unsafe extern "C" fn(*const ReceiveCreateV3) -> Instance,
    recv_destroy: unsafe extern "C" fn(Instance),
    recv_capture_v3: unsafe extern "C" fn(Instance, *mut c_void, *mut AudioFrameV3, *mut c_void, u32) -> i32,
    recv_free_audio_v3: unsafe extern "C" fn(Instance, *const AudioFrameV3),
    recv_free_metadata: unsafe extern "C" fn(Instance, *const MetadataFrame),
    recv_get_no_connections: unsafe extern "C" fn(Instance) -> i32,
    recv_set_tally: unsafe extern "C" fn(Instance, *const Tally) -> bool,
    receive_connect: unsafe extern "C" fn(Instance, *const Source),
    /// None: the runtime is older than NDI 6.2.
    advertising: Option<Advertising>,
    send_create: unsafe extern "C" fn(*const SendCreate) -> Instance,
    send_destroy: unsafe extern "C" fn(Instance),
    send_send_audio_v3: unsafe extern "C" fn(Instance, *const AudioFrameV3),
    send_get_no_connections: unsafe extern "C" fn(Instance, u32) -> i32,
    send_get_tally: unsafe extern "C" fn(Instance, *mut Tally, u32) -> bool,
    send_add_connection_metadata: unsafe extern "C" fn(Instance, *const MetadataFrame),
}

/// The SDK calls that advertise a receiver and follow what a control tool does to it.
///
/// Why: they are found together, so that a receiver is never advertised when its source changes cannot be read.
struct Advertising {
    advertiser_create: unsafe extern "C" fn(*const c_void) -> Instance,
    advertiser_add_receiver: unsafe extern "C" fn(Instance, Instance, bool, bool, *const c_char) -> bool,
    advertiser_delete_receiver: unsafe extern "C" fn(Instance, Instance) -> bool,
    receive_get_source_name: unsafe extern "C" fn(Instance, *mut *const c_char, u32) -> bool,
    receive_free_string: unsafe extern "C" fn(Instance, *const c_char),
}

impl Advertising {
    /// Finds the calls in the library (None: one of them is not there).
    ///
    /// Why: an older runtime must still load, so a missing call is not an error.
    fn find(library: &libloading::Library) -> Option<Advertising> {
        macro_rules! symbol {
            ($name:literal) => {
                *unsafe { library.get($name) }.ok()?
            };
        }
        Some(Advertising {
            advertiser_create: symbol!(b"NDIlib_recv_advertiser_create\0"),
            advertiser_add_receiver: symbol!(b"NDIlib_recv_advertiser_add_receiver\0"),
            advertiser_delete_receiver: symbol!(b"NDIlib_recv_advertiser_del_receiver\0"),
            receive_get_source_name: symbol!(b"NDIlib_recv_get_source_name\0"),
            receive_free_string: symbol!(b"NDIlib_recv_free_string\0"),
        })
    }
}

/// The one receiver advertiser of this process. It lives as long as the Tap.
///
/// Why: all four receivers are added to the same advertiser.
struct Advertiser(Instance);
unsafe impl Send for Advertiser {}

/// The advertiser, or the reason why there is none. It tries again after 30 seconds (see retry.rs).
///
/// Why: the SDK gives no advertiser while no NDI Discovery Server is configured.
static ADVERTISER: Retry<Mutex<Advertiser>> = Retry::new(Duration::from_secs(30));

/// Gives the advertiser. The first call that succeeds makes it (with the discovery server of the NDI configuration).
///
/// Why: `Receiver::advertise` needs it. The mutex lets one receiver thread at a time use it, as the SDK asks.
fn advertiser(advertising: &Advertising) -> Option<&'static Mutex<Advertiser>> {
    ADVERTISER
        .get(false, || {
            let instance = unsafe { (advertising.advertiser_create)(std::ptr::null()) };
            if instance.is_null() {
                return Err("no NDI Discovery Server is configured".into());
            }
            Ok(Mutex::new(Advertiser(instance)))
        })
        .ok()
}

/// Gives true when a receiver can be advertised: a runtime with advertising and a configured NDI Discovery Server.
///
/// Why: only then can a control tool connect a receiver that takes no source (receivers.rs `needs_receiver`).
pub fn can_advertise() -> bool {
    runtime().ok().and_then(|ndi| ndi.advertising.as_ref()).and_then(advertiser).is_some()
}

// The SDK's calls are thread safe. Here, one thread at a time uses each instance, as the SDK asks.
unsafe impl Send for Ndi {}
unsafe impl Sync for Ndi {}

/// Gives the library paths to try, in order (see the file comment).
///
/// Why: the runtime is in a different place on each OS and for each installer.
fn candidates() -> Vec<String> {
    let mut paths = Vec::new();
    if let Ok(library_path) = std::env::var("WBS_NDI_LIB") {
        paths.push(library_path);
    }
    #[cfg(target_os = "windows")]
    let file = "Processing.NDI.Lib.x64.dll";
    #[cfg(target_os = "macos")]
    let file = "libndi.dylib";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let file = "libndi.so.6";
    for variable in ["NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5"] {
        if let Ok(runtime_folder) = std::env::var(variable) {
            paths.push(format!("{runtime_folder}/{file}"));
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            paths.push(format!("{runtime_folder}/libndi.so.5"));
        }
    }
    #[cfg(target_os = "windows")]
    paths.push(file.into());
    #[cfg(target_os = "macos")]
    paths.extend(["/usr/local/lib/libndi.dylib".into(), "/Library/NDI SDK for Apple/lib/macOS/libndi.dylib".into(), file.into()]);
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        paths.extend(["libndi.so.6", "libndi.so.5", "libndi.so", "/usr/local/lib/libndi.so.6", "/usr/local/lib/libndi.so", "/usr/lib/x86_64-linux-gnu/libndi.so.6", "/opt/ndi/lib/libndi.so.6"].map(String::from));
        if let Some(home) = std::env::var_os("HOME") {
            // The Linux SDK's installer unpacks "NDI SDK for Linux" in the folder where it runs.
            let home = home.to_string_lossy();
            paths.push(format!("{home}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6"));
        }
    }
    paths
}

impl Ndi {
    /// Loads the first library that opens from `candidates`.
    ///
    /// Why: `load` calls this until it succeeds. The error tells the user how to install the runtime.
    fn open() -> Result<Ndi, String> {
        let mut tried = Vec::new();
        for library_path in candidates() {
            match unsafe { libloading::Library::new(&library_path) } {
                Ok(library) => return Self::bind(library, library_path),
                Err(_) => tried.push(library_path),
            }
        }
        Err("NDI runtime not installed (install the NDI Tools / runtime, or set WBS_NDI_LIB)".into())
    }

    /// Finds each SDK call in the library and initializes the SDK.
    ///
    /// Why: a missing call or a refused initialize gives an error with the path, not a crash later.
    fn bind(library: libloading::Library, path: String) -> Result<Ndi, String> {
        macro_rules! symbol {
            ($name:literal) => {
                *unsafe { library.get($name) }.map_err(|load_error| format!("{path}: {load_error}"))?
            };
        }
        let ndi = Ndi {
            initialize: symbol!(b"NDIlib_initialize\0"),
            version: symbol!(b"NDIlib_version\0"),
            find_create_v2: symbol!(b"NDIlib_find_create_v2\0"),
            find_destroy: symbol!(b"NDIlib_find_destroy\0"),
            find_get_current_sources: symbol!(b"NDIlib_find_get_current_sources\0"),
            recv_create_v3: symbol!(b"NDIlib_recv_create_v3\0"),
            recv_destroy: symbol!(b"NDIlib_recv_destroy\0"),
            recv_capture_v3: symbol!(b"NDIlib_recv_capture_v3\0"),
            recv_free_audio_v3: symbol!(b"NDIlib_recv_free_audio_v3\0"),
            recv_free_metadata: symbol!(b"NDIlib_recv_free_metadata\0"),
            recv_get_no_connections: symbol!(b"NDIlib_recv_get_no_connections\0"),
            recv_set_tally: symbol!(b"NDIlib_recv_set_tally\0"),
            receive_connect: symbol!(b"NDIlib_recv_connect\0"),
            advertising: Advertising::find(&library),
            send_create: symbol!(b"NDIlib_send_create\0"),
            send_destroy: symbol!(b"NDIlib_send_destroy\0"),
            send_send_audio_v3: symbol!(b"NDIlib_send_send_audio_v3\0"),
            send_get_no_connections: symbol!(b"NDIlib_send_get_no_connections\0"),
            send_get_tally: symbol!(b"NDIlib_send_get_tally\0"),
            send_add_connection_metadata: symbol!(b"NDIlib_send_add_connection_metadata\0"),
            path: path.clone(),
            _library: library,
        };
        if !unsafe { (ndi.initialize)() } {
            return Err(format!("{path}: NDIlib_initialize refused (this CPU lacks SSE4.2?)"));
        }
        Ok(ndi)
    }

    /// Gives the version text of the runtime ("" when the SDK gives none).
    ///
    /// Why: GET /api/ndi shows it as `.runtime.version`, so that the user can see that the runtime loaded.
    pub fn version(&self) -> String {
        let text = unsafe { (self.version)() };
        if text.is_null() { String::new() } else { unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned() }
    }
}

/// The loaded runtime, or the last error. A failed load tries again after 30 seconds (see retry.rs).
///
/// Why: a runtime installed while the Tap runs loads without a restart (NDI.WBSps.ca#1).
static RUNTIME: Retry<Ndi> = Retry::new(Duration::from_secs(30));

/// Gives the runtime. The first call loads it. Err gives the reason when it does not load.
///
/// Why: all wrappers need the runtime. A success stays. After a failure, the next call more than 30 seconds later
/// tries again, so that the workers (receivers.rs, transmitters.rs) and the finder find a runtime installed later.
pub fn runtime() -> Result<&'static Ndi, String> {
    load(false)
}

/// Gives the runtime, as `runtime` does. `force` tries to load it again at once when it is not loaded.
///
/// Why: GET /api/ndi forces the try, so that the face shows a runtime at once after it is installed.
pub fn load(force: bool) -> Result<&'static Ndi, String> {
    RUNTIME.get(force, || {
        let ndi = Ndi::open()?;
        wbs_log::information("ndi", &format!("NDI runtime loaded: {}", ndi.path));
        Ok(ndi)
    })
}

/// A finder of each NDI source on the network, and of this machine's own sources.
///
/// Why: the face's SOURCE list shows the sources that the finder hears.
pub struct Finder(Instance);
unsafe impl Send for Finder {}

impl Finder {
    /// Makes a finder (None: no runtime, or the SDK refused).
    ///
    /// Why: lib.rs makes one finder for the whole rack.
    pub fn new() -> Option<Finder> {
        let ndi = runtime().ok()?;
        let settings = FindCreate { show_local_sources: true, p_groups: std::ptr::null(), p_extra_ips: std::ptr::null() };
        let instance = unsafe { (ndi.find_create_v2)(&settings) };
        (!instance.is_null()).then_some(Finder(instance))
    }
    /// Gives (name, address) of each source that the finder hears now.
    ///
    /// Why: lib.rs puts this list into the rack's state each second.
    pub fn sources(&self) -> Vec<(String, String)> {
        let Ok(ndi) = runtime() else { return Vec::new() };
        let mut source_count = 0u32;
        let sources = unsafe { (ndi.find_get_current_sources)(self.0, &mut source_count) };
        if sources.is_null() {
            return Vec::new();
        }
        (0..source_count as usize)
            .map(|source_index| {
                let source = unsafe { *sources.add(source_index) };
                let text_of = |text: *const c_char| if text.is_null() { String::new() } else { unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned() };
                (text_of(source.p_ndi_name), text_of(source.p_url_address))
            })
            .collect()
    }
}

impl Drop for Finder {
    /// Destroys the SDK's finder. Why: each SDK instance must be destroyed once.
    fn drop(&mut self) {
        if let Ok(ndi) = runtime() {
            unsafe { (ndi.find_destroy)(self.0) }
        }
    }
}

/// A receiver of one NDI source (or of none), audio only.
///
/// Why: each NDI receive thread (receivers.rs) owns one receiver. It keeps the receiver when the source changes, so
/// that a control tool keeps seeing the same receiver.
pub struct Receiver {
    instance: Instance,
    /// The receiver is on the advertiser's list.
    advertised: bool,
}
unsafe impl Send for Receiver {}

/// The error when the receiver's connection fails.
///
/// Why: receivers.rs drops the receiver and connects again after 1 second.
#[derive(Debug)]
pub struct Lost;

/// The timestamp of a frame whose sender gives none (NDIlib_recv_timestamp_undefined).
pub const TIMESTAMP_UNKNOWN: i64 = i64::MAX;

/// One captured audio frame: the rate in hertz and the planar channels at MXL level.
///
/// Why: receivers.rs writes these channels into the MXL flow as they are. It keeps one `Audio` from frame to frame, so that a
/// frame allocates nothing.
#[derive(Default)]
pub struct Audio {
    pub rate: u32,
    /// When the sender gave the frame to its SDK (Software Development Kit), in steps of 100 nanoseconds since 1970
    /// UTC (Coordinated Universal Time). `TIMESTAMP_UNKNOWN`: the sender gives none.
    pub timestamp: i64,
    pub channels: Vec<Vec<f64>>,
}

/// One captured frame: audio (it is in the `Audio` that `capture` got), or the XML text of a metadata frame.
///
/// Why: the sender's connection metadata (its identity, meta.rs) comes on the same call as its audio.
pub enum Frame {
    Audio,
    Meta(String),
}

impl Receiver {
    /// Makes a receiver of the source `source` ("": no source yet), seen on the network as `name` (None: no runtime,
    /// or the SDK refused).
    ///
    /// Why: it asks for audio only, so that no video uses the network.
    pub fn new(source: &str, name: &str) -> Option<Receiver> {
        let ndi = runtime().ok()?;
        let source_name = CString::new(source).ok()?;
        let own_name = CString::new(name).ok()?;
        let settings = ReceiveCreateV3 {
            source_to_connect_to: Source { p_ndi_name: if source.is_empty() { std::ptr::null() } else { source_name.as_ptr() }, p_url_address: std::ptr::null() },
            color_format: COLOR_FASTEST,
            bandwidth: BANDWIDTH_AUDIO_ONLY,
            allow_video_fields: false,
            p_ndi_recv_name: own_name.as_ptr(),
        };
        let instance = unsafe { (ndi.recv_create_v3)(&settings) };
        (!instance.is_null()).then_some(Receiver { instance, advertised: false })
    }

    /// Changes the source of the receiver to `source` ("": no source).
    ///
    /// Why: receivers.rs follows SOURCE and RECEIVE without a new receiver.
    pub fn connect(&self, source: &str) {
        let (Ok(ndi), Ok(source_name)) = (runtime(), CString::new(source)) else { return };
        let target = Source { p_ndi_name: source_name.as_ptr(), p_url_address: std::ptr::null() };
        // The SDK copies the name, so `source_name` may go after the call.
        unsafe { (ndi.receive_connect)(self.instance, if source.is_empty() { std::ptr::null() } else { &target }) };
    }

    /// Lists the receiver on the NDI Discovery Server, where control tools can connect it. Gives true when it is
    /// listed. It gives false while the runtime is too old or no discovery server is configured.
    ///
    /// Why: NDI.WBSps.ca#8. receivers.rs calls it until it gives true.
    pub fn advertise(&mut self) -> bool {
        if !self.advertised {
            if let Some(advertising) = runtime().ok().and_then(|ndi| ndi.advertising.as_ref()) {
                if let Some(list) = advertiser(advertising) {
                    let list = lock(list);
                    // Controlling and monitoring are allowed. No input group.
                    self.advertised = unsafe { (advertising.advertiser_add_receiver)(list.0, self.instance, true, true, std::ptr::null()) };
                }
            }
        }
        self.advertised
    }

    /// Gives the name of the receiver's source when the SDK says that it changed since the last call ("": no source),
    /// else None. It does not wait.
    ///
    /// Why: a control tool connects the receiver inside the SDK. receivers.rs takes the new source into SOURCE.
    pub fn source_change(&self) -> Option<String> {
        let advertising = runtime().ok()?.advertising.as_ref()?;
        let mut name: *const c_char = std::ptr::null();
        let changed = unsafe { (advertising.receive_get_source_name)(self.instance, &mut name, 0) };
        let text = if name.is_null() {
            String::new()
        } else {
            let text = unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned();
            unsafe { (advertising.receive_free_string)(self.instance, name) };
            text
        };
        changed.then_some(text)
    }

    /// Waits up to `timeout_milliseconds` for audio, which goes into `audio`, or metadata. Ok(None): no such frame came in that time. Err: the
    /// connection failed.
    ///
    /// Why: receivers.rs calls this in its loop. The time limit lets the loop write silence and see its stop flag. The
    /// metadata frames carry the sender's identity (meta.rs).
    pub fn capture(&self, timeout_milliseconds: u32, audio: &mut Audio) -> Result<Option<Frame>, Lost> {
        let Ok(ndi) = runtime() else { return Err(Lost) };
        let mut frame = AudioFrameV3::default();
        let mut metadata = MetadataFrame { length: 0, timecode: 0, p_data: std::ptr::null_mut() };
        let frame_type = unsafe { (ndi.recv_capture_v3)(self.instance, std::ptr::null_mut(), &mut frame, (&mut metadata as *mut MetadataFrame).cast(), timeout_milliseconds) };
        match frame_type {
            FRAME_AUDIO => {
                let is_read = unsafe { read_planar(&frame, audio) }.is_some();
                unsafe { (ndi.recv_free_audio_v3)(self.instance, &frame) };
                Ok(is_read.then_some(Frame::Audio))
            }
            FRAME_METADATA => {
                let text = if metadata.p_data.is_null() { String::new() } else { unsafe { CStr::from_ptr(metadata.p_data) }.to_string_lossy().into_owned() };
                unsafe { (ndi.recv_free_metadata)(self.instance, &metadata) };
                Ok(Some(Frame::Meta(text)))
            }
            FRAME_ERROR => Err(Lost),
            _ => Ok(None),
        }
    }

    /// Gives the number of connections of the receiver.
    ///
    /// Why: GET /api/ndi gives it as `.rx[n].connections`.
    pub fn connections(&self) -> i32 {
        runtime().map(|ndi| unsafe { (ndi.recv_get_no_connections)(self.instance) }).unwrap_or(0)
    }

    /// Sends the tally `tally` upstream, to the source. Gives false while the receiver is not connected.
    ///
    /// Why: receivers.rs sends PROGRAM while wbs-ndi-rx<n> is routed live, so that the source's own tally lights. The SDK
    /// keeps the value and sends it again when the receiver connects.
    pub fn set_tally(&self, tally: Tally) -> bool {
        runtime().is_ok_and(|ndi| unsafe { (ndi.recv_set_tally)(self.instance, &tally) })
    }
}

impl Drop for Receiver {
    /// Destroys the SDK's receiver. Why: each SDK instance must be destroyed once.
    fn drop(&mut self) {
        if let Ok(ndi) = runtime() {
            // A receiver leaves the advertiser's list before it is destroyed.
            if self.advertised {
                if let Some(advertising) = &ndi.advertising {
                    if let Some(list) = advertiser(advertising) {
                        unsafe { (advertising.advertiser_delete_receiver)(lock(list).0, self.instance) };
                    }
                }
            }
            unsafe { (ndi.recv_destroy)(self.instance) }
        }
    }
}

/// The sample rates that a frame can have. Why: the rate comes from the sender, and the size of the flow that is made for it
/// follows from it.
const RATES: std::ops::RangeInclusive<u32> = 8_000..=192_000;

/// Reads the frame's planar float channels at MXL level into `audio` (None, and `audio` as it was: the frame is not planar
/// float, it is empty, its rate is not in RATES, or its stride or data pointer cannot hold the channel rows).
///
/// Why: the SDK gives one block with a stride. The MXL flow takes one vector for each channel. The stride comes with a
/// frame from the network side, so it is checked before any row is read: a negative stride would point far outside the
/// block, a short one would read the next row or past the block, and an uneven one would give a row that is not aligned.
///
/// # Safety
/// `frame` is a frame that the SDK filled: p_data holds no_channels rows of channel_stride_in_bytes. The SDK gives no
/// length of the block, so this one fact cannot be checked here.
unsafe fn read_planar(frame: &AudioFrameV3, audio: &mut Audio) -> Option<()> {
    if frame.fourcc != FOURCC_FLTP || frame.p_data.is_null() || frame.no_channels <= 0 || frame.no_samples <= 0 {
        return None;
    }
    let rate = u32::try_from(frame.sample_rate).ok().filter(|rate| RATES.contains(rate))?;
    let channel_count = frame.no_channels as usize;
    let sample_count = frame.no_samples as usize;
    let stride = usize::try_from(frame.channel_stride_in_bytes).ok()?;
    let row_length = sample_count.checked_mul(std::mem::size_of::<f32>())?;
    if stride < row_length || !stride.is_multiple_of(std::mem::align_of::<f32>()) || !(frame.p_data as usize).is_multiple_of(std::mem::align_of::<f32>()) {
        return None;
    }
    // The end of the last row must be a distance that a pointer can hold (this matters on a 32-bit machine).
    (channel_count - 1).checked_mul(stride)?.checked_add(row_length).filter(|length| *length <= isize::MAX as usize)?;
    audio.channels.resize_with(channel_count, Vec::new);
    for (channel, samples) in audio.channels.iter_mut().enumerate() {
        let row = frame.p_data.add(channel * stride) as *const f32;
        samples.clear();
        samples.extend(std::slice::from_raw_parts(row, sample_count).iter().map(|sample| f64::from(*sample * NDI_TO_MXL)));
    }
    (audio.rate, audio.timestamp) = (rate, frame.timestamp);
    Some(())
}

/// An audio sender, seen on the network as "<THIS MACHINE> (<name>)".
///
/// Why: each NDI transmit thread (transmitters.rs) owns one sender.
pub struct Sender(Instance);
unsafe impl Send for Sender {}

impl Sender {
    /// Makes a sender named `name` (None: no runtime, or the SDK refused).
    ///
    /// Why: transmitters.rs makes one sender for each transmitter that is on.
    pub fn new(name: &str) -> Option<Sender> {
        let ndi = runtime().ok()?;
        let own_name = CString::new(name).ok()?;
        // The MXL ring sets the pace of the audio. The SDK must not clock it again.
        let settings = SendCreate { p_ndi_name: own_name.as_ptr(), p_groups: std::ptr::null(), clock_video: false, clock_audio: false };
        let instance = unsafe { (ndi.send_create)(&settings) };
        (!instance.is_null()).then_some(Sender(instance))
    }

    /// Sends planar channels (MXL level) at `rate` hertz. The SDK gets the channels at NDI level.
    ///
    /// Why: a program that sends now and then needs no buffer of its own.
    pub fn send(&self, rate: u32, channels: &[Vec<f32>]) {
        self.send_with(rate, channels, &mut Vec::new());
    }

    /// Sends like `send`, with `room` for the samples of the block meanwhile.
    ///
    /// Why: transmitters.rs calls this for each block that it reads from the MXL flow, and keeps `room`, so that a block
    /// allocates nothing.
    pub fn send_with(&self, rate: u32, channels: &[Vec<f32>], room: &mut Vec<f32>) {
        let Ok(ndi) = runtime() else { return };
        let sample_count = channels.iter().map(Vec::len).min().unwrap_or(0);
        if sample_count == 0 {
            return;
        }
        room.clear();
        for channel in channels {
            room.extend(channel[..sample_count].iter().map(|sample| sample / NDI_TO_MXL));
        }
        let frame = AudioFrameV3 {
            sample_rate: rate as i32,
            no_channels: channels.len() as i32,
            no_samples: sample_count as i32,
            timecode: TIMECODE_SYNTHESIZE,
            fourcc: FOURCC_FLTP,
            p_data: room.as_mut_ptr() as *mut u8,
            channel_stride_in_bytes: (sample_count * 4) as i32,
            p_metadata: std::ptr::null(),
            timestamp: 0,
        };
        unsafe { (ndi.send_send_audio_v3)(self.0, &frame) };
    }

    /// Adds one XML element to the metadata that the SDK sends to each receiver when it connects. A NUL in `xml`
    /// adds nothing.
    ///
    /// Why: transmitters.rs gives each new sender its identity (meta.rs): the IS-04 device id and the web control link that
    /// NDI Studio Monitor shows (NDI.WBSps.ca#5).
    pub fn add_connection_metadata(&self, xml: &str) {
        let (Ok(ndi), Ok(text)) = (runtime(), CString::new(xml)) else { return };
        let metadata = MetadataFrame { length: text.as_bytes_with_nul().len() as i32, timecode: TIMECODE_SYNTHESIZE, p_data: text.as_ptr() as *mut c_char };
        // The SDK copies the text, so `text` may go after the call.
        unsafe { (ndi.send_add_connection_metadata)(self.0, &metadata) };
    }

    /// Gives the number of NDI receivers that take this sender.
    ///
    /// Why: the face shows it under TAKEN BY.
    pub fn connections(&self) -> i32 {
        runtime().map(|ndi| unsafe { (ndi.send_get_no_connections)(self.0, 0) }).unwrap_or(0)
    }

    /// Gives the tally that the receivers of this sender send now (program, preview). It does not wait.
    ///
    /// Why: transmitters.rs reads it each 500 milliseconds for GET /api/ndi and the IS-07 tallies.
    pub fn tally(&self) -> Tally {
        let mut tally = Tally::default();
        if let Ok(ndi) = runtime() {
            // Timeout 0: the SDK fills the current tally at once; its boolean only tells if the tally changed.
            unsafe { (ndi.send_get_tally)(self.0, &mut tally, 0) };
        }
        tally
    }
}

impl Drop for Sender {
    /// Destroys the SDK's sender. Why: each SDK instance must be destroyed once.
    fn drop(&mut self) {
        if let Ok(ndi) = runtime() {
            unsafe { (ndi.send_destroy)(self.0) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that each structure has the SDK's 64-bit size and offsets.
    #[test]
    fn layouts_are_the_sdks() {
        // 64-bit SDK sizes (Processing.NDI.structs.h): the audio frame is 4+4+4+(4)+8+4+(4)+8+4+(4)+8+8 = 64.
        assert_eq!(std::mem::size_of::<AudioFrameV3>(), 64);
        assert_eq!(std::mem::offset_of!(AudioFrameV3, timecode), 16);
        assert_eq!(std::mem::offset_of!(AudioFrameV3, p_data), 32);
        assert_eq!(std::mem::offset_of!(AudioFrameV3, channel_stride_in_bytes), 40);
        assert_eq!(std::mem::offset_of!(AudioFrameV3, timestamp), 56);
        assert_eq!(std::mem::size_of::<Source>(), 16);
        assert_eq!(std::mem::size_of::<ReceiveCreateV3>(), 40);
        assert_eq!(std::mem::offset_of!(ReceiveCreateV3, p_ndi_recv_name), 32);
        assert_eq!(std::mem::size_of::<SendCreate>(), 24);
        assert_eq!(std::mem::size_of::<FindCreate>(), 24);
        assert_eq!(std::mem::size_of::<Tally>(), 2);
        assert_eq!(std::mem::size_of::<MetadataFrame>(), 24);
        assert_eq!(std::mem::offset_of!(MetadataFrame, p_data), 16);
        assert_eq!(FOURCC_FLTP, 0x7054_4C46);
    }

    /// Reads a frame into a new `Audio`.
    unsafe fn planar(frame: &AudioFrameV3) -> Option<Audio> {
        let mut audio = Audio::default();
        read_planar(frame, &mut audio).map(|()| audio)
    }

    /// The second frame of the same size goes into the room of the first: it allocates nothing. A frame that is refused
    /// leaves what was read before.
    #[test]
    fn a_frame_goes_into_the_room_of_the_one_before() {
        let mut data: Vec<f32> = vec![0.1, 0.2, 0.3, 0.4];
        let frame = |channels: i32, samples: i32, data: &mut [f32]| AudioFrameV3 { sample_rate: 48000, no_channels: channels, no_samples: samples, fourcc: FOURCC_FLTP, p_data: data.as_mut_ptr() as *mut u8, channel_stride_in_bytes: 8, ..Default::default() };
        let mut audio = Audio::default();
        assert!(unsafe { read_planar(&frame(2, 2, &mut data), &mut audio) }.is_some());
        let first = audio.channels.clone();
        data.reverse();
        let mut is_read = false;
        let found = wbs_pass_proof::watch(|| is_read = unsafe { read_planar(&frame(2, 2, &mut data), &mut audio) }.is_some());
        assert_eq!((is_read, found), (true, wbs_pass_proof::Found::NOTHING));
        assert_eq!(audio.channels, [[first[1][1], first[1][0]], [first[0][1], first[0][0]]]);
        let second = audio.channels.clone();
        assert!(unsafe { read_planar(&frame(2, 0, &mut data), &mut audio) }.is_none());
        assert_eq!((audio.rate, &audio.channels), (48000, &second));
        assert!(unsafe { read_planar(&frame(1, 1, &mut data), &mut audio) }.is_some());
        assert_eq!(audio.channels, [[second[0][0]]], "a smaller frame leaves nothing of the one before");
    }

    /// Checks that `planar` reads each channel row with the stride, and changes NDI level to MXL level.
    #[test]
    fn planar_reads_each_channel_row() {
        let mut data: Vec<f32> = vec![0.1, 0.2, 0.3, 0.0, -0.1, -0.2, -0.3, 0.0]; // The stride is 4 samples; 3 are used.
        let frame = AudioFrameV3 {
            sample_rate: 48000,
            no_channels: 2,
            no_samples: 3,
            fourcc: FOURCC_FLTP,
            p_data: data.as_mut_ptr() as *mut u8,
            channel_stride_in_bytes: 16,
            ..Default::default()
        };
        let planes = unsafe { planar(&frame) }.unwrap();
        assert_eq!(planes.rate, 48000);
        assert_eq!(planes.channels.len(), 2);
        // +4 dBu in NDI (1.0) is −20 dBFS in the pool (0.1).
        assert!((planes.channels[1][2] + 0.03).abs() < 1e-6);
        assert!((planes.channels[0][0] - 0.01).abs() < 1e-6);
    }

    /// Checks that `planar` refuses a sample rate that no sound has.
    #[test]
    fn planar_refuses_a_rate_that_cannot_be() {
        let mut data: Vec<f32> = vec![0.0; 8];
        let start = data.as_mut_ptr() as *mut u8;
        let frame = |sample_rate: i32| AudioFrameV3 { sample_rate, no_channels: 2, no_samples: 3, fourcc: FOURCC_FLTP, p_data: start, channel_stride_in_bytes: 16, ..Default::default() };
        for rate in [i32::MIN, 0, 1, 7_999, 192_001, i32::MAX] {
            assert!(unsafe { planar(&frame(rate)) }.is_none(), "{rate}");
        }
        for rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
            assert_eq!(unsafe { planar(&frame(rate)) }.unwrap().rate, rate as u32);
        }
    }

    /// Checks that `planar` refuses a stride or a data pointer that cannot hold the channel rows.
    #[test]
    fn planar_refuses_a_bad_stride() {
        let mut data: Vec<f32> = vec![0.0; 8];
        let start = data.as_mut_ptr() as *mut u8;
        let frame = |p_data: *mut u8, channel_stride_in_bytes: i32| AudioFrameV3 {
            sample_rate: 48000,
            no_channels: 2,
            no_samples: 3,
            fourcc: FOURCC_FLTP,
            p_data,
            channel_stride_in_bytes,
            ..Default::default()
        };
        // Negative, zero, shorter than one row of 3 samples (12 bytes), and not a multiple of 4.
        for stride in [i32::MIN, -16, 0, 4, 8, 13, 14] {
            assert!(unsafe { planar(&frame(start, stride)) }.is_none(), "stride {stride}");
        }
        // A data pointer that is not aligned for a float. It is never read.
        assert!(unsafe { planar(&frame(start.wrapping_add(1), 16)) }.is_none());
        // Rows with no padding are the shortest good stride.
        assert!(unsafe { planar(&frame(start, 12)) }.is_some());
    }

    /// Checks the tally both ways with the real runtime: a receiver of our own sender sends PROGRAM, and the sender
    /// reads it (as NDI Studio Monitor does to a transmitter). Skipped when the NDI SDK is not in $HOME.
    #[test]
    fn tally_loops_back_from_a_receiver() {
        let Some(home) = std::env::var_os("HOME") else { return };
        if !std::path::Path::new(&format!("{}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6", home.to_string_lossy())).exists() || runtime().is_err() {
            return;
        }
        let name = format!("WBS TALLY TEST {}", std::process::id());
        let sender = Sender::new(&name).expect("sender");
        let full = format!("{} ({name})", wbs_sdp::host_name().to_ascii_uppercase());
        let receiver = Receiver::new(&full, "WBS TALLY TEST RX").expect("receiver");
        receiver.set_tally(Tally { on_program: true, on_preview: false });
        let started = std::time::Instant::now();
        while sender.tally() != (Tally { on_program: true, on_preview: false }) {
            assert!(started.elapsed() < Duration::from_secs(15), "the sender never saw PROGRAM from {full}");
            sender.send(48000, &[vec![0.0; 480]]);
            let _ = receiver.capture(10, &mut Audio::default());
        }
        eprintln!("PROGRAM from the receiver reached the sender in {:?}", started.elapsed());
        receiver.set_tally(Tally::default());
        let started = std::time::Instant::now();
        while sender.tally().on_program {
            assert!(started.elapsed() < Duration::from_secs(5), "PROGRAM never went off");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Checks the identity with the real runtime: a receiver of our own sender gets its connection metadata, with
    /// the web control link and the Ward-Beck identity (NDI.WBSps.ca#5). Skipped when the NDI SDK is not in $HOME.
    #[test]
    fn identity_reaches_a_receiver() {
        let Some(home) = std::env::var_os("HOME") else { return };
        if !std::path::Path::new(&format!("{}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6", home.to_string_lossy())).exists() || runtime().is_err() {
            return;
        }
        let name = format!("WBS META TEST {}", std::process::id());
        let sender = Sender::new(&name).expect("sender");
        for element in crate::meta::sender_elements(2, &name) {
            sender.add_connection_metadata(&element);
        }
        let full = format!("{} ({name})", wbs_sdp::host_name().to_ascii_uppercase());
        let receiver = Receiver::new(&full, "WBS META TEST RX").expect("receiver");
        let (mut identity, mut web) = (None, false);
        let started = std::time::Instant::now();
        while identity.is_none() || !web {
            assert!(started.elapsed() < Duration::from_secs(15), "the receiver never got the identity of {full}");
            sender.send(48000, &[vec![0.0; 480]]);
            if let Ok(Some(Frame::Meta(xml))) = receiver.capture(10, &mut Audio::default()) {
                if xml.contains("web_control=\"http://") {
                    eprintln!("web control as the receiver gets it: {xml}");
                    web = true;
                }
                identity = identity.or(crate::meta::parse(&xml));
            }
        }
        eprintln!("the identity reached the receiver in {:?}", started.elapsed());
        assert_eq!(identity, Some(crate::meta::SenderId { device_id: crate::meta::device_id(), transmitter: 2 }));
    }

    /// Checks that a runtime that was missing at the first try loads at a later try, without a restart.
    /// Skipped when the NDI SDK is not in $HOME/NDI SDK for Linux.
    #[test]
    fn runtime_installed_later_loads() {
        let Some(home) = std::env::var_os("HOME") else { return };
        let sdk = format!("{}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6", home.to_string_lossy());
        if !std::path::Path::new(&sdk).exists() {
            return;
        }
        let retry: Retry<Ndi> = Retry::new(Duration::from_secs(3600));
        let missing = || match unsafe { libloading::Library::new("/nonexistent/libndi.so.6") } {
            Ok(library) => Ndi::bind(library, "/nonexistent/libndi.so.6".into()),
            Err(load_error) => Err(load_error.to_string()),
        };
        assert!(retry.get(false, missing).is_err(), "not installed at the first try");
        let installed = || Ndi::bind(unsafe { libloading::Library::new(&sdk) }.map_err(|load_error| load_error.to_string())?, sdk.clone());
        let ndi = retry.get(true, installed).expect("the next try loads the runtime");
        assert_eq!(ndi.path, sdk);
    }
}
