// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The binding to the NDI® runtime: the finder, the audio receiver and the audio sender, their tally, and the
//! sender's connection metadata (its identity, meta.rs).
//!
//! Why a separate file: this is the only file that calls the NDI SDK. The Tap loads the runtime at run time. It
//! never links it and this repo never ships it. No SDK file is in this repo. The user installs the NDI runtime or
//! SDK, which has its own licence. lib.rs, tx.rs and rx.rs use this file.
//!
//! The structures are the SDK's C layouts (Processing.NDI.structs.h, .Find.h, .Recv.h, .Send.h of SDK v5 / v6).
//! A test checks their sizes and offsets.
//!
//! The Tap looks for the library in this order. The first library found is used:
//! - WBS_NDI_LIB: a full path (an override).
//! - $NDI_RUNTIME_DIR_V6, then $NDI_RUNTIME_DIR_V5: the variable of the runtime installers (Windows, and the Linux SDK).
//! - Linux: libndi.so.6, libndi.so.5, libndi.so (the loader's path, /usr/local/lib, /usr/lib/x86_64-linux-gnu,
//!   /opt/ndi/lib, the SDK's lib/x86_64-linux-gnu in $HOME).
//!
//! A failed load tries again after 30 s, so a runtime installed while the Tap runs is found without a restart.
//! - macOS: /usr/local/lib/libndi.dylib, /Library/NDI SDK for Apple/lib/macOS/libndi.dylib.
//! - Windows: Processing.NDI.Lib.x64.dll.
//!
//! NDI® is a registered trademark of Vizrt NDI AB.

use crate::retry::Retry;
use std::ffi::{c_char, c_void, CStr, CString};
use std::time::Duration;

/// An instance handle that the SDK gives (a finder, a receiver or a sender).
///
/// Why: the SDK's calls take this opaque pointer. The wrappers below own one each.
pub type Inst = *mut c_void;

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
pub struct RecvCreateV3 {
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

/// NDIlib_metadata_frame_t: one XML text.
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
/// The gain from an NDI sample to an MXL sample: 0.1 (−20 dB). A sender multiplies by 10 (+20 dB).
///
/// Why: in NDI, float 1.0 is +4 dBu, with 20 dB of headroom above it (the SDK's documented level). The MXL pool
/// uses SMPTE RP 155: +4 dBu = −20 dBFS (0.1). This gain keeps the same level in dBu on both sides.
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
    _lib: libloading::Library,
    initialize: unsafe extern "C" fn() -> bool,
    version: unsafe extern "C" fn() -> *const c_char,
    find_create_v2: unsafe extern "C" fn(*const FindCreate) -> Inst,
    find_destroy: unsafe extern "C" fn(Inst),
    find_get_current_sources: unsafe extern "C" fn(Inst, *mut u32) -> *const Source,
    recv_create_v3: unsafe extern "C" fn(*const RecvCreateV3) -> Inst,
    recv_destroy: unsafe extern "C" fn(Inst),
    recv_capture_v3: unsafe extern "C" fn(Inst, *mut c_void, *mut AudioFrameV3, *mut c_void, u32) -> i32,
    recv_free_audio_v3: unsafe extern "C" fn(Inst, *const AudioFrameV3),
    recv_free_metadata: unsafe extern "C" fn(Inst, *const MetadataFrame),
    recv_get_no_connections: unsafe extern "C" fn(Inst) -> i32,
    recv_set_tally: unsafe extern "C" fn(Inst, *const Tally) -> bool,
    send_create: unsafe extern "C" fn(*const SendCreate) -> Inst,
    send_destroy: unsafe extern "C" fn(Inst),
    send_send_audio_v3: unsafe extern "C" fn(Inst, *const AudioFrameV3),
    send_get_no_connections: unsafe extern "C" fn(Inst, u32) -> i32,
    send_get_tally: unsafe extern "C" fn(Inst, *mut Tally, u32) -> bool,
    send_add_connection_metadata: unsafe extern "C" fn(Inst, *const MetadataFrame),
}

// The SDK's calls are thread safe. Here, one thread at a time uses each instance, as the SDK asks.
unsafe impl Send for Ndi {}
unsafe impl Sync for Ndi {}

/// Gives the library paths to try, in order (see the file comment).
///
/// Why: the runtime is in a different place on each OS and for each installer.
fn candidates() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(p) = std::env::var("WBS_NDI_LIB") {
        v.push(p);
    }
    #[cfg(target_os = "windows")]
    let file = "Processing.NDI.Lib.x64.dll";
    #[cfg(target_os = "macos")]
    let file = "libndi.dylib";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let file = "libndi.so.6";
    for var in ["NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5"] {
        if let Ok(d) = std::env::var(var) {
            v.push(format!("{d}/{file}"));
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            v.push(format!("{d}/libndi.so.5"));
        }
    }
    #[cfg(target_os = "windows")]
    v.push(file.into());
    #[cfg(target_os = "macos")]
    v.extend(["/usr/local/lib/libndi.dylib".into(), "/Library/NDI SDK for Apple/lib/macOS/libndi.dylib".into(), file.into()]);
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        v.extend(["libndi.so.6", "libndi.so.5", "libndi.so", "/usr/local/lib/libndi.so.6", "/usr/local/lib/libndi.so", "/usr/lib/x86_64-linux-gnu/libndi.so.6", "/opt/ndi/lib/libndi.so.6"].map(String::from));
        if let Some(h) = std::env::var_os("HOME") {
            // The Linux SDK's installer unpacks "NDI SDK for Linux" in the folder where it runs.
            let h = h.to_string_lossy();
            v.push(format!("{h}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6"));
        }
    }
    v
}

impl Ndi {
    /// Loads the first library that opens from `candidates`.
    ///
    /// Why: `load` calls this until it succeeds. The error tells the user how to install the runtime.
    fn open() -> Result<Ndi, String> {
        let mut tried = Vec::new();
        for p in candidates() {
            match unsafe { libloading::Library::new(&p) } {
                Ok(lib) => return Self::bind(lib, p),
                Err(_) => tried.push(p),
            }
        }
        Err("NDI runtime not installed (install the NDI Tools / runtime, or set WBS_NDI_LIB)".into())
    }

    /// Finds each SDK call in the library and initializes the SDK.
    ///
    /// Why: a missing call or a refused initialize gives an error with the path, not a crash later.
    fn bind(lib: libloading::Library, path: String) -> Result<Ndi, String> {
        macro_rules! sym {
            ($name:literal) => {
                *unsafe { lib.get($name) }.map_err(|e| format!("{path}: {e}"))?
            };
        }
        let n = Ndi {
            initialize: sym!(b"NDIlib_initialize\0"),
            version: sym!(b"NDIlib_version\0"),
            find_create_v2: sym!(b"NDIlib_find_create_v2\0"),
            find_destroy: sym!(b"NDIlib_find_destroy\0"),
            find_get_current_sources: sym!(b"NDIlib_find_get_current_sources\0"),
            recv_create_v3: sym!(b"NDIlib_recv_create_v3\0"),
            recv_destroy: sym!(b"NDIlib_recv_destroy\0"),
            recv_capture_v3: sym!(b"NDIlib_recv_capture_v3\0"),
            recv_free_audio_v3: sym!(b"NDIlib_recv_free_audio_v3\0"),
            recv_free_metadata: sym!(b"NDIlib_recv_free_metadata\0"),
            recv_get_no_connections: sym!(b"NDIlib_recv_get_no_connections\0"),
            recv_set_tally: sym!(b"NDIlib_recv_set_tally\0"),
            send_create: sym!(b"NDIlib_send_create\0"),
            send_destroy: sym!(b"NDIlib_send_destroy\0"),
            send_send_audio_v3: sym!(b"NDIlib_send_send_audio_v3\0"),
            send_get_no_connections: sym!(b"NDIlib_send_get_no_connections\0"),
            send_get_tally: sym!(b"NDIlib_send_get_tally\0"),
            send_add_connection_metadata: sym!(b"NDIlib_send_add_connection_metadata\0"),
            path: path.clone(),
            _lib: lib,
        };
        if !unsafe { (n.initialize)() } {
            return Err(format!("{path}: NDIlib_initialize refused (this CPU lacks SSE4.2?)"));
        }
        Ok(n)
    }

    /// Gives the version text of the runtime ("" when the SDK gives none).
    ///
    /// Why: GET /api/ndi shows it as `.runtime.version`, so that the user can see that the runtime loaded.
    pub fn version(&self) -> String {
        let p = unsafe { (self.version)() };
        if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
    }
}

/// The loaded runtime, or the last error. A failed load tries again after 30 s (see retry.rs).
///
/// Why: a runtime installed while the Tap runs loads without a restart (NDI.WBSps.ca#1).
static RUNTIME: Retry<Ndi> = Retry::new(Duration::from_secs(30));

/// Gives the runtime. The first call loads it. Err gives the reason when it does not load.
///
/// Why: all wrappers need the runtime. A success stays. After a failure, the next call more than 30 s later
/// tries again, so that the workers (rx.rs, tx.rs) and the finder find a runtime installed later.
pub fn lib() -> Result<&'static Ndi, String> {
    load(false)
}

/// Gives the runtime, as `lib` does. `force` tries to load it again at once when it is not loaded.
///
/// Why: GET /api/ndi forces the try, so that the face shows a runtime at once after it is installed.
pub fn load(force: bool) -> Result<&'static Ndi, String> {
    RUNTIME.get(force, || {
        let n = Ndi::open()?;
        wbs_log::info("ndi", &format!("NDI runtime loaded: {}", n.path));
        Ok(n)
    })
}

/// A finder of each NDI source on the network, and of this machine's own sources.
///
/// Why: the face's SOURCE list shows the sources that the finder hears.
pub struct Finder(Inst);
unsafe impl Send for Finder {}

impl Finder {
    /// Makes a finder (None: no runtime, or the SDK refused).
    ///
    /// Why: lib.rs makes one finder for the whole rack.
    pub fn new() -> Option<Finder> {
        let n = lib().ok()?;
        let c = FindCreate { show_local_sources: true, p_groups: std::ptr::null(), p_extra_ips: std::ptr::null() };
        let i = unsafe { (n.find_create_v2)(&c) };
        (!i.is_null()).then_some(Finder(i))
    }
    /// Gives (name, url) of each source that the finder hears now.
    ///
    /// Why: lib.rs puts this list into the rack's state each 1 s.
    pub fn sources(&self) -> Vec<(String, String)> {
        let Ok(n) = lib() else { return Vec::new() };
        let mut count = 0u32;
        let p = unsafe { (n.find_get_current_sources)(self.0, &mut count) };
        if p.is_null() {
            return Vec::new();
        }
        (0..count as usize)
            .map(|k| {
                let s = unsafe { *p.add(k) };
                let txt = |c: *const c_char| if c.is_null() { String::new() } else { unsafe { CStr::from_ptr(c) }.to_string_lossy().into_owned() };
                (txt(s.p_ndi_name), txt(s.p_url_address))
            })
            .collect()
    }
}

impl Drop for Finder {
    /// Destroys the SDK's finder. Why: each SDK instance must be destroyed once.
    fn drop(&mut self) {
        if let Ok(n) = lib() {
            unsafe { (n.find_destroy)(self.0) }
        }
    }
}

/// A receiver of one NDI source, audio only.
///
/// Why: each NDI RX thread (rx.rs) owns one receiver.
pub struct Receiver(Inst);
unsafe impl Send for Receiver {}

/// The error when the receiver's connection fails.
///
/// Why: rx.rs drops the receiver and connects again after 1 s.
#[derive(Debug)]
pub struct Lost;

/// One captured audio frame: the rate in Hz and the planar channels at MXL level.
///
/// Why: rx.rs writes these channels into the MXL flow as they are.
pub struct Audio {
    pub rate: u32,
    pub chans: Vec<Vec<f64>>,
}

/// One captured frame: audio, or the XML text of a metadata frame.
///
/// Why: the sender's connection metadata (its identity, meta.rs) comes on the same call as its audio.
pub enum Frame {
    Audio(Audio),
    Meta(String),
}

impl Receiver {
    /// Makes a receiver of the source `source`, seen on the network as `name` (None: no runtime, or the SDK refused).
    ///
    /// Why: it asks for audio only, so that no video uses the network.
    pub fn new(source: &str, name: &str) -> Option<Receiver> {
        let n = lib().ok()?;
        let src = CString::new(source).ok()?;
        let me = CString::new(name).ok()?;
        let c = RecvCreateV3 {
            source_to_connect_to: Source { p_ndi_name: src.as_ptr(), p_url_address: std::ptr::null() },
            color_format: COLOR_FASTEST,
            bandwidth: BANDWIDTH_AUDIO_ONLY,
            allow_video_fields: false,
            p_ndi_recv_name: me.as_ptr(),
        };
        let i = unsafe { (n.recv_create_v3)(&c) };
        (!i.is_null()).then_some(Receiver(i))
    }

    /// Waits up to `timeout_ms` for audio or metadata. Ok(None): no such frame came in that time. Err: the
    /// connection failed.
    ///
    /// Why: rx.rs calls this in its loop. The time limit lets the loop write silence and see its stop flag. The
    /// metadata frames carry the sender's identity (meta.rs).
    pub fn capture(&self, timeout_ms: u32) -> Result<Option<Frame>, Lost> {
        let Ok(n) = lib() else { return Err(Lost) };
        let mut f = AudioFrameV3::default();
        let mut m = MetadataFrame { length: 0, timecode: 0, p_data: std::ptr::null_mut() };
        let t = unsafe { (n.recv_capture_v3)(self.0, std::ptr::null_mut(), &mut f, (&mut m as *mut MetadataFrame).cast(), timeout_ms) };
        match t {
            FRAME_AUDIO => {
                let out = unsafe { planar(&f) };
                unsafe { (n.recv_free_audio_v3)(self.0, &f) };
                Ok(out.map(Frame::Audio))
            }
            FRAME_METADATA => {
                let txt = if m.p_data.is_null() { String::new() } else { unsafe { CStr::from_ptr(m.p_data) }.to_string_lossy().into_owned() };
                unsafe { (n.recv_free_metadata)(self.0, &m) };
                Ok(Some(Frame::Meta(txt)))
            }
            FRAME_ERROR => Err(Lost),
            _ => Ok(None),
        }
    }

    /// Gives the number of connections of the receiver.
    ///
    /// Why: GET /api/ndi gives it as `.rx[n].connections`.
    pub fn connections(&self) -> i32 {
        lib().map(|n| unsafe { (n.recv_get_no_connections)(self.0) }).unwrap_or(0)
    }

    /// Sends the tally `t` upstream, to the source. Gives false while the receiver is not connected.
    ///
    /// Why: rx.rs sends PROGRAM while wbs-ndi-rx<n> is routed live, so that the source's own tally lights. The SDK
    /// keeps the value and sends it again when the receiver connects.
    pub fn set_tally(&self, t: Tally) -> bool {
        lib().is_ok_and(|n| unsafe { (n.recv_set_tally)(self.0, &t) })
    }
}

impl Drop for Receiver {
    /// Destroys the SDK's receiver. Why: each SDK instance must be destroyed once.
    fn drop(&mut self) {
        if let Ok(n) = lib() {
            unsafe { (n.recv_destroy)(self.0) }
        }
    }
}

/// Gives the frame's planar float channels at MXL level (None: the frame is not planar float, or it is empty).
///
/// Why: the SDK gives one block with a stride. The MXL flow takes one vector for each channel.
///
/// # Safety
/// `f` is a frame that the SDK filled: p_data holds no_channels rows of channel_stride_in_bytes.
unsafe fn planar(f: &AudioFrameV3) -> Option<Audio> {
    if f.fourcc != FOURCC_FLTP || f.p_data.is_null() || f.no_channels <= 0 || f.no_samples <= 0 {
        return None;
    }
    let ns = f.no_samples as usize;
    let chans = (0..f.no_channels as usize)
        .map(|c| {
            let row = f.p_data.add(c * f.channel_stride_in_bytes as usize) as *const f32;
            std::slice::from_raw_parts(row, ns).iter().map(|v| (*v * NDI_TO_MXL) as f64).collect()
        })
        .collect();
    Some(Audio { rate: f.sample_rate.max(1) as u32, chans })
}

/// An audio sender, seen on the network as "<THIS MACHINE> (<name>)".
///
/// Why: each NDI TX thread (tx.rs) owns one sender.
pub struct Sender(Inst);
unsafe impl Send for Sender {}

impl Sender {
    /// Makes a sender named `name` (None: no runtime, or the SDK refused).
    ///
    /// Why: tx.rs makes one sender for each transmitter that is on.
    pub fn new(name: &str) -> Option<Sender> {
        let n = lib().ok()?;
        let me = CString::new(name).ok()?;
        // The MXL ring sets the pace of the audio. The SDK must not clock it again.
        let c = SendCreate { p_ndi_name: me.as_ptr(), p_groups: std::ptr::null(), clock_video: false, clock_audio: false };
        let i = unsafe { (n.send_create)(&c) };
        (!i.is_null()).then_some(Sender(i))
    }

    /// Sends planar channels (MXL level) at `rate` Hz. The SDK gets the channels at NDI level.
    ///
    /// Why: tx.rs calls this for each block that it reads from the MXL flow.
    pub fn send(&self, rate: u32, chans: &[Vec<f32>]) {
        let Ok(n) = lib() else { return };
        let ns = chans.iter().map(Vec::len).min().unwrap_or(0);
        if ns == 0 {
            return;
        }
        let mut buf: Vec<f32> = Vec::with_capacity(ns * chans.len());
        for c in chans {
            buf.extend(c[..ns].iter().map(|v| v / NDI_TO_MXL));
        }
        let f = AudioFrameV3 {
            sample_rate: rate as i32,
            no_channels: chans.len() as i32,
            no_samples: ns as i32,
            timecode: TIMECODE_SYNTHESIZE,
            fourcc: FOURCC_FLTP,
            p_data: buf.as_mut_ptr() as *mut u8,
            channel_stride_in_bytes: (ns * 4) as i32,
            p_metadata: std::ptr::null(),
            timestamp: 0,
        };
        unsafe { (n.send_send_audio_v3)(self.0, &f) };
    }

    /// Adds one XML element to the metadata that the SDK sends to each receiver when it connects. A NUL in `xml`
    /// adds nothing.
    ///
    /// Why: tx.rs gives each new sender its identity (meta.rs): the IS-04 device id and the web control link that
    /// NDI Studio Monitor shows (NDI.WBSps.ca#5).
    pub fn add_connection_metadata(&self, xml: &str) {
        let (Ok(n), Ok(c)) = (lib(), CString::new(xml)) else { return };
        let m = MetadataFrame { length: c.as_bytes_with_nul().len() as i32, timecode: TIMECODE_SYNTHESIZE, p_data: c.as_ptr() as *mut c_char };
        // The SDK copies the text, so `c` may go after the call.
        unsafe { (n.send_add_connection_metadata)(self.0, &m) };
    }

    /// Gives the number of NDI receivers that take this sender.
    ///
    /// Why: the face shows it under TAKEN BY.
    pub fn connections(&self) -> i32 {
        lib().map(|n| unsafe { (n.send_get_no_connections)(self.0, 0) }).unwrap_or(0)
    }

    /// Gives the tally that the receivers of this sender send now (program, preview). It does not wait.
    ///
    /// Why: tx.rs reads it each 500 ms for GET /api/ndi and the IS-07 tallies.
    pub fn tally(&self) -> Tally {
        let mut t = Tally::default();
        if let Ok(n) = lib() {
            // Timeout 0: the SDK fills the current tally at once; its bool only tells if the tally changed.
            unsafe { (n.send_get_tally)(self.0, &mut t, 0) };
        }
        t
    }
}

impl Drop for Sender {
    /// Destroys the SDK's sender. Why: each SDK instance must be destroyed once.
    fn drop(&mut self) {
        if let Ok(n) = lib() {
            unsafe { (n.send_destroy)(self.0) }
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
        assert_eq!(std::mem::size_of::<RecvCreateV3>(), 40);
        assert_eq!(std::mem::offset_of!(RecvCreateV3, p_ndi_recv_name), 32);
        assert_eq!(std::mem::size_of::<SendCreate>(), 24);
        assert_eq!(std::mem::size_of::<FindCreate>(), 24);
        assert_eq!(std::mem::size_of::<Tally>(), 2);
        assert_eq!(std::mem::size_of::<MetadataFrame>(), 24);
        assert_eq!(std::mem::offset_of!(MetadataFrame, p_data), 16);
        assert_eq!(FOURCC_FLTP, 0x7054_4C46);
    }

    /// Checks that `planar` reads each channel row with the stride, and changes NDI level to MXL level.
    #[test]
    fn planar_reads_each_channel_row() {
        let mut data: Vec<f32> = vec![0.1, 0.2, 0.3, 0.0, -0.1, -0.2, -0.3, 0.0]; // The stride is 4 samples; 3 are used.
        let f = AudioFrameV3 {
            sample_rate: 48000,
            no_channels: 2,
            no_samples: 3,
            fourcc: FOURCC_FLTP,
            p_data: data.as_mut_ptr() as *mut u8,
            channel_stride_in_bytes: 16,
            ..Default::default()
        };
        let a = unsafe { planar(&f) }.unwrap();
        assert_eq!(a.rate, 48000);
        assert_eq!(a.chans.len(), 2);
        // +4 dBu in NDI (1.0) is −20 dBFS in the pool (0.1).
        assert!((a.chans[1][2] + 0.03).abs() < 1e-6);
        assert!((a.chans[0][0] - 0.01).abs() < 1e-6);
    }

    /// Checks the tally both ways with the real runtime: a receiver of our own sender sends PROGRAM, and the sender
    /// reads it (as NDI Studio Monitor does to a transmitter). Skipped when the NDI SDK is not in $HOME.
    #[test]
    fn tally_loops_back_from_a_receiver() {
        let Some(h) = std::env::var_os("HOME") else { return };
        if !std::path::Path::new(&format!("{}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6", h.to_string_lossy())).exists() || lib().is_err() {
            return;
        }
        let name = format!("WBS TALLY TEST {}", std::process::id());
        let s = Sender::new(&name).expect("sender");
        let full = format!("{} ({name})", wbs_sdp::host_name().to_ascii_uppercase());
        let r = Receiver::new(&full, "WBS TALLY TEST RX").expect("receiver");
        r.set_tally(Tally { on_program: true, on_preview: false });
        let t0 = std::time::Instant::now();
        while s.tally() != (Tally { on_program: true, on_preview: false }) {
            assert!(t0.elapsed() < Duration::from_secs(15), "the sender never saw PROGRAM from {full}");
            s.send(48000, &[vec![0.0; 480]]);
            let _ = r.capture(10);
        }
        eprintln!("PROGRAM from the receiver reached the sender in {:?}", t0.elapsed());
        r.set_tally(Tally::default());
        let t0 = std::time::Instant::now();
        while s.tally().on_program {
            assert!(t0.elapsed() < Duration::from_secs(5), "PROGRAM never went off");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Checks the identity with the real runtime: a receiver of our own sender gets its connection metadata, with
    /// the web control link and the Ward-Beck identity (NDI.WBSps.ca#5). Skipped when the NDI SDK is not in $HOME.
    #[test]
    fn identity_reaches_a_receiver() {
        let Some(h) = std::env::var_os("HOME") else { return };
        if !std::path::Path::new(&format!("{}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6", h.to_string_lossy())).exists() || lib().is_err() {
            return;
        }
        let name = format!("WBS META TEST {}", std::process::id());
        let s = Sender::new(&name).expect("sender");
        for e in crate::meta::sender_elements(2, &name) {
            s.add_connection_metadata(&e);
        }
        let full = format!("{} ({name})", wbs_sdp::host_name().to_ascii_uppercase());
        let r = Receiver::new(&full, "WBS META TEST RX").expect("receiver");
        let (mut id, mut web) = (None, false);
        let t0 = std::time::Instant::now();
        while id.is_none() || !web {
            assert!(t0.elapsed() < Duration::from_secs(15), "the receiver never got the identity of {full}");
            s.send(48000, &[vec![0.0; 480]]);
            if let Ok(Some(Frame::Meta(x))) = r.capture(10) {
                if x.contains("web_control=\"http://") {
                    eprintln!("web control as the receiver gets it: {x}");
                    web = true;
                }
                id = id.or(crate::meta::parse(&x));
            }
        }
        eprintln!("the identity reached the receiver in {:?}", t0.elapsed());
        assert_eq!(id, Some(crate::meta::SenderId { device_id: crate::meta::device_id(), tx: 2 }));
    }

    /// Checks that a runtime that was missing at the first try loads at a later try, without a restart.
    /// Skipped when the NDI SDK is not in $HOME/NDI SDK for Linux.
    #[test]
    fn runtime_installed_later_loads() {
        let Some(h) = std::env::var_os("HOME") else { return };
        let sdk = format!("{}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6", h.to_string_lossy());
        if !std::path::Path::new(&sdk).exists() {
            return;
        }
        let r: Retry<Ndi> = Retry::new(Duration::from_secs(3600));
        let missing = || match unsafe { libloading::Library::new("/nonexistent/libndi.so.6") } {
            Ok(lib) => Ndi::bind(lib, "/nonexistent/libndi.so.6".into()),
            Err(e) => Err(e.to_string()),
        };
        assert!(r.get(false, missing).is_err(), "not installed at the first try");
        let installed = || Ndi::bind(unsafe { libloading::Library::new(&sdk) }.map_err(|e| e.to_string())?, sdk.clone());
        let n = r.get(true, installed).expect("the next try loads the runtime");
        assert_eq!(n.path, sdk);
    }
}
