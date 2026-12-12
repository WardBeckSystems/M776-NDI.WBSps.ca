// Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca).
//! The NDI® runtime, loaded at run time (never linked, never shipped here): the few calls of the NDI SDK the audio
//! sender, receiver and finder use. The structures are the SDK's C layouts (Processing.NDI.structs.h, .Find.h,
//! .Recv.h, .Send.h of SDK v5 / v6). No SDK file is in this repo; the user installs the NDI runtime or SDK, which
//! carries its own licence. NDI® is a registered trademark of Vizrt NDI AB.
//!
//! Where the library is looked for, first found wins:
//!   WBS_NDI_LIB                          a full path (override)
//!   $NDI_RUNTIME_DIR_V6 / _V5            the runtime installers' variable (Windows, and the Linux SDK's)
//!   Linux    libndi.so.6, libndi.so.5, libndi.so (the loader's path, /usr/local/lib, the SDK's lib/x86_64-linux-gnu)
//!   macOS    /usr/local/lib/libndi.dylib, /Library/NDI SDK for Apple/lib/macOS/libndi.dylib
//!   Windows  Processing.NDI.Lib.x64.dll

use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;

pub type Inst = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    pub p_ndi_name: *const c_char,
    pub p_url_address: *const c_char,
}

#[repr(C)]
pub struct FindCreate {
    pub show_local_sources: bool,
    pub p_groups: *const c_char,
    pub p_extra_ips: *const c_char,
}

#[repr(C)]
pub struct RecvCreateV3 {
    pub source_to_connect_to: Source,
    pub color_format: i32,
    pub bandwidth: i32,
    pub allow_video_fields: bool,
    pub p_ndi_recv_name: *const c_char,
}

#[repr(C)]
pub struct SendCreate {
    pub p_ndi_name: *const c_char,
    pub p_groups: *const c_char,
    pub clock_video: bool,
    pub clock_audio: bool,
}

/// NDIlib_audio_frame_v3_t
#[repr(C)]
pub struct AudioFrameV3 {
    pub sample_rate: i32,
    pub no_channels: i32,
    pub no_samples: i32,
    pub timecode: i64,
    pub fourcc: u32,
    pub p_data: *mut u8,
    /// channel_stride_in_bytes (planar float) / data_size_in_bytes (compressed): a union in the SDK
    pub channel_stride_in_bytes: i32,
    pub p_metadata: *const c_char,
    pub timestamp: i64,
}

impl Default for AudioFrameV3 {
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

/// NDI_LIB_FOURCC('F','L','T','p'): planar 32-bit float, the only audio the SDK hands out uncompressed.
pub const FOURCC_FLTP: u32 = (b'F' as u32) | (b'L' as u32) << 8 | (b'T' as u32) << 16 | (b'p' as u32) << 24;
/// NDI's audio reference: float 1.0 is +4 dBu with 20 dB of headroom above it (the SDK's documented level), where
/// the MXL pool is SMPTE RP 155, +4 dBu = -20 dBFS (0.1). An NDI sample × NDI_TO_MXL is the MXL sample; out, × 10.
pub const NDI_TO_MXL: f32 = 0.1;
/// NDIlib_recv_bandwidth_audio_only
pub const BANDWIDTH_AUDIO_ONLY: i32 = 10;
/// NDIlib_recv_color_format_fastest
pub const COLOR_FASTEST: i32 = 100;
/// NDIlib_send_timecode_synthesize
pub const TIMECODE_SYNTHESIZE: i64 = i64::MAX;
/// NDIlib_frame_type_e
pub const FRAME_AUDIO: i32 = 2;
pub const FRAME_ERROR: i32 = 4;

/// The calls, resolved once.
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
    recv_get_no_connections: unsafe extern "C" fn(Inst) -> i32,
    send_create: unsafe extern "C" fn(*const SendCreate) -> Inst,
    send_destroy: unsafe extern "C" fn(Inst),
    send_send_audio_v3: unsafe extern "C" fn(Inst, *const AudioFrameV3),
    send_get_no_connections: unsafe extern "C" fn(Inst, u32) -> i32,
}

// The SDK's calls are thread safe (one instance used by one thread at a time here, as the SDK asks).
unsafe impl Send for Ndi {}
unsafe impl Sync for Ndi {}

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
        v.extend(["libndi.so.6", "libndi.so.5", "libndi.so", "/usr/local/lib/libndi.so.6", "/usr/local/lib/libndi.so"].map(String::from));
        if let Some(h) = std::env::var_os("HOME") {
            // the Linux SDK's installer unpacks "NDI SDK for Linux" where it is run
            let h = h.to_string_lossy();
            v.push(format!("{h}/NDI SDK for Linux/lib/x86_64-linux-gnu/libndi.so.6"));
        }
    }
    v
}

impl Ndi {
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
            recv_get_no_connections: sym!(b"NDIlib_recv_get_no_connections\0"),
            send_create: sym!(b"NDIlib_send_create\0"),
            send_destroy: sym!(b"NDIlib_send_destroy\0"),
            send_send_audio_v3: sym!(b"NDIlib_send_send_audio_v3\0"),
            send_get_no_connections: sym!(b"NDIlib_send_get_no_connections\0"),
            path: path.clone(),
            _lib: lib,
        };
        if !unsafe { (n.initialize)() } {
            return Err(format!("{path}: NDIlib_initialize refused (this CPU lacks SSE4.2?)"));
        }
        Ok(n)
    }

    pub fn version(&self) -> String {
        let p = unsafe { (self.version)() };
        if p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
    }
}

/// The runtime, loaded the first time anything asks (Err: why not).
pub fn lib() -> Result<&'static Ndi, &'static str> {
    static L: OnceLock<Result<Ndi, String>> = OnceLock::new();
    match L.get_or_init(Ndi::open) {
        Ok(n) => Ok(n),
        Err(e) => Err(e.as_str()),
    }
}

/// A finder of every NDI source on the network (and this machine's own).
pub struct Finder(Inst);
unsafe impl Send for Finder {}

impl Finder {
    pub fn new() -> Option<Finder> {
        let n = lib().ok()?;
        let c = FindCreate { show_local_sources: true, p_groups: std::ptr::null(), p_extra_ips: std::ptr::null() };
        let i = unsafe { (n.find_create_v2)(&c) };
        (!i.is_null()).then_some(Finder(i))
    }
    /// (name, url) of each source heard now.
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
    fn drop(&mut self) {
        if let Ok(n) = lib() {
            unsafe { (n.find_destroy)(self.0) }
        }
    }
}

/// An audio-only receiver of one source.
pub struct Receiver(Inst);
unsafe impl Send for Receiver {}

/// The receiver's connection failed.
#[derive(Debug)]
pub struct Lost;

/// One captured audio frame: planar channels.
pub struct Audio {
    pub rate: u32,
    pub chans: Vec<Vec<f64>>,
}

impl Receiver {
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

    /// Wait up to `timeout_ms` for audio. Ok(None): nothing (or not audio) in that time; Err: the connection failed.
    pub fn capture(&self, timeout_ms: u32) -> Result<Option<Audio>, Lost> {
        let Ok(n) = lib() else { return Err(Lost) };
        let mut f = AudioFrameV3::default();
        let t = unsafe { (n.recv_capture_v3)(self.0, std::ptr::null_mut(), &mut f, std::ptr::null_mut(), timeout_ms) };
        match t {
            FRAME_AUDIO => {
                let out = unsafe { planar(&f) };
                unsafe { (n.recv_free_audio_v3)(self.0, &f) };
                Ok(out)
            }
            FRAME_ERROR => Err(Lost),
            _ => Ok(None),
        }
    }

    pub fn connections(&self) -> i32 {
        lib().map(|n| unsafe { (n.recv_get_no_connections)(self.0) }).unwrap_or(0)
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        if let Ok(n) = lib() {
            unsafe { (n.recv_destroy)(self.0) }
        }
    }
}

/// The frame's planar float channels (None: not planar float, or empty).
///
/// # Safety
/// `f` is a frame the SDK filled: p_data holds no_channels rows of channel_stride_in_bytes.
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
pub struct Sender(Inst);
unsafe impl Send for Sender {}

impl Sender {
    pub fn new(name: &str) -> Option<Sender> {
        let n = lib().ok()?;
        let me = CString::new(name).ok()?;
        // the MXL ring paces the audio already: the SDK does not clock it again
        let c = SendCreate { p_ndi_name: me.as_ptr(), p_groups: std::ptr::null(), clock_video: false, clock_audio: false };
        let i = unsafe { (n.send_create)(&c) };
        (!i.is_null()).then_some(Sender(i))
    }

    /// Send planar channels at `rate`.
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

    pub fn connections(&self) -> i32 {
        lib().map(|n| unsafe { (n.send_get_no_connections)(self.0, 0) }).unwrap_or(0)
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        if let Ok(n) = lib() {
            unsafe { (n.send_destroy)(self.0) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_are_the_sdks() {
        // 64-bit SDK sizes (Processing.NDI.structs.h): the audio frame is 4+4+4+(4)+8+4+(4)+8+4+(4)+8+8 = 64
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
        assert_eq!(FOURCC_FLTP, 0x7054_4C46);
    }

    #[test]
    fn planar_reads_each_channel_row() {
        let mut data: Vec<f32> = vec![0.1, 0.2, 0.3, 0.0, -0.1, -0.2, -0.3, 0.0]; // stride 4 samples, 3 used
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
        // +4 dBu in NDI (1.0) is -20 dBFS in the pool (0.1)
        assert!((a.chans[1][2] + 0.03).abs() < 1e-6);
        assert!((a.chans[0][0] - 0.01).abs() < 1e-6);
    }
}
