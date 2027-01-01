//! Far-end reference audio: Windows WASAPI loopback capture, a bounded
//! reference ring for echo cancellation, and automatic "not-me" learning from
//! speaker output.

use crate::config::Config;
use crate::dsp::Processor;
use crate::profile::VoiceProfile;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32};
#[cfg(windows)]
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;

/// Bounded mono sample ring shared between the loopback thread and the audio
/// path (or control loop). Capacity is 2 seconds at 96 kHz (preallocated).
pub struct FarEndBuffer {
    inner: Mutex<FarInner>,
}

struct FarInner {
    buf: VecDeque<f32>,
    cap: usize,
    pushed: u64,
    dropped: u64,
}

/// Snapshot of reference-ring health for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FarEndStats {
    pub buffered: usize,
    pub capacity: usize,
    pub pushed_samples: u64,
    pub dropped_samples: u64,
}

impl FarEndBuffer {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1024);
        Self {
            inner: Mutex::new(FarInner {
                buf: VecDeque::with_capacity(cap),
                cap,
                pushed: 0,
                dropped: 0,
            }),
        }
    }

    /// Push mono far-end samples, dropping the oldest when full.
    pub fn push(&self, samples: &[f32]) {
        let mut g = self.inner.lock();
        for &s in samples {
            if g.buf.len() == g.cap {
                g.buf.pop_front();
                g.dropped += 1;
            }
            g.buf.push_back(if s.is_finite() { s } else { 0.0 });
            g.pushed += 1;
        }
    }

    /// Number of samples currently buffered, plus lifetime push/drop counters.
    pub fn stats(&self) -> FarEndStats {
        let g = self.inner.lock();
        FarEndStats {
            buffered: g.buf.len(),
            capacity: g.cap,
            pushed_samples: g.pushed,
            dropped_samples: g.dropped,
        }
    }

    /// Newest buffered sample without consuming it.
    pub fn latest(&self) -> Option<f32> {
        self.inner.lock().buf.back().copied()
    }

    /// Consume up to `max` oldest samples into a new vector (used by offline
    /// diagnostics and not-me learning helpers).
    pub fn drain_to_vec(&self, max: usize) -> Vec<f32> {
        let mut g = self.inner.lock();
        let n = max.min(g.buf.len());
        let out: Vec<f32> = g.buf.drain(..n).collect();
        out
    }

    /// Copy up to `out.len()` oldest samples out of the ring (for AEC).
    pub fn pop_into(&self, out: &mut [f32]) -> usize {
        let mut g = self.inner.lock();
        let n = out.len().min(g.buf.len());
        for slot in out.iter_mut().take(n) {
            *slot = g.buf.pop_front().unwrap_or(0.0);
        }
        n
    }

    /// Copy the newest `max` samples without consuming them.
    pub fn snapshot_latest(&self, max: usize) -> Vec<f32> {
        let g = self.inner.lock();
        let n = max.min(g.buf.len());
        g.buf.iter().skip(g.buf.len() - n).copied().collect()
    }

    pub fn clear(&self) {
        self.inner.lock().buf.clear();
    }

    pub fn len(&self) -> usize {
        self.inner.lock().buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Extract the feature vectors and pitches of the frames in `samples` that
/// pass the same loudness gate as enrollment (without touching any profile).
/// Runs the shared FFT/pitch feature extraction once per frame; callers apply
/// the returned frames to the live profile under the processor lock, so a
/// concurrent live label is never overwritten by a stale profile clone.
pub fn collect_not_me_frames(
    samples: &[f32],
    sample_rate: u32,
    max_frames: u64,
) -> Vec<(Vec<f32>, Option<f32>)> {
    let default = Config::default();
    collect_not_me_frames_with(samples, sample_rate, max_frames, default.fft_len, default.hop)
}

/// Like [`collect_not_me_frames`], but extracts features with the configured
/// FFT geometry so they match the frames the live processor extracts.
pub fn collect_not_me_frames_with(
    samples: &[f32],
    sample_rate: u32,
    max_frames: u64,
    fft_len: usize,
    hop: usize,
) -> Vec<(Vec<f32>, Option<f32>)> {
    let mut frames = Vec::new();
    if samples.is_empty() || max_frames == 0 || sample_rate < 8000 {
        return frames;
    }
    let cfg = Config {
        fft_len,
        hop,
        ..Config::default()
    };
    let mut proc = Processor::new(cfg, VoiceProfile::default());
    let fft_len = proc.fft_len();
    let hop = proc.hop();
    if samples.len() < fft_len || hop == 0 {
        return frames;
    }
    let mut i = 0usize;
    while i + fft_len <= samples.len() && (frames.len() as u64) < max_frames {
        if let Some(frame) = proc.extract_learning_frame(&samples[i..i + fft_len], sample_rate) {
            frames.push(frame);
        }
        i += hop;
    }
    frames
}

/// Learn a block of far-end/speaker samples as "not-me" frames using the exact
/// same feature extraction as live processing. Returns the number of frames
/// added to the profile (bounded by `max_frames`).
#[cfg_attr(not(test), allow(dead_code))]
pub fn learn_not_me_from_samples(
    profile: &mut VoiceProfile,
    samples: &[f32],
    sample_rate: u32,
    max_frames: u64,
) -> u64 {
    let frames = collect_not_me_frames(samples, sample_rate, max_frames);
    let before = profile.not_me_count;
    for (features, pitch) in &frames {
        profile.update(features, *pitch, false);
    }
    profile.not_me_count - before
}

/// RMS in dBFS of a block (used to skip silent loopback windows).
pub fn block_rms_dbfs(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let sum: f64 = samples
        .iter()
        .filter(|s| s.is_finite())
        .map(|&s| (s as f64) * (s as f64))
        .sum();
    (10.0 * ((sum / samples.len() as f64) + 1e-12).log10()) as f32
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::audio::Resampler;
    use std::ffi::c_void;
    use windows_sys::core::{GUID, HRESULT};
    use windows_sys::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows_sys::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    const CLSID_MMDEVICE_ENUMERATOR: GUID = GUID {
        data1: 0xBCDE0395,
        data2: 0xE52F,
        data3: 0x467C,
        data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    };
    const IID_IMMDEVICE_ENUMERATOR: GUID = GUID {
        data1: 0xA95664D2,
        data2: 0x9614,
        data3: 0x4F35,
        data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    };
    const IID_IAUDIO_CLIENT: GUID = GUID {
        data1: 0x1CB9AD4C,
        data2: 0xDBFA,
        data3: 0x4C32,
        data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
    };
    const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID {
        data1: 0xC8ADBD64,
        data2: 0xE71E,
        data3: 0x48A0,
        data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
    };

    #[repr(C)]
    struct ComVtbl {
        query_interface:
            unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct EnumeratorVtbl {
        base: ComVtbl,
        enum_audio_endpoints: unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> HRESULT,
        get_default_audio_endpoint:
            unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT,
        get_device: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT,
        register_endpoint_notification_callback:
            unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT,
        unregister_endpoint_notification_callback:
            unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    }

    #[repr(C)]
    struct DeviceVtbl {
        base: ComVtbl,
        activate: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            u32,
            *const c_void,
            *mut *mut c_void,
        ) -> HRESULT,
        open_property_store: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT,
        get_id: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT,
        get_state: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
    }

    #[repr(C)]
    struct AudioClientVtbl {
        base: ComVtbl,
        initialize: unsafe extern "system" fn(
            *mut c_void,
            i32,
            u32,
            i64,
            i64,
            *const WAVEFORMATEX,
            *const GUID,
        ) -> HRESULT,
        get_buffer_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
        get_stream_latency: unsafe extern "system" fn(*mut c_void, *mut i64) -> HRESULT,
        get_current_padding: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
        is_format_supported: unsafe extern "system" fn(
            *mut c_void,
            i32,
            *const WAVEFORMATEX,
            *mut *mut WAVEFORMATEX,
        ) -> HRESULT,
        get_mix_format: unsafe extern "system" fn(*mut c_void, *mut *mut WAVEFORMATEX) -> HRESULT,
        get_device_period: unsafe extern "system" fn(*mut c_void, *mut i64, *mut i64) -> HRESULT,
        start: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        stop: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        reset: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        set_event_handle: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
        get_service: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    }

    #[repr(C)]
    struct CaptureClientVtbl {
        base: ComVtbl,
        get_buffer: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut u8,
            *mut u32,
            *mut u32,
            *mut u64,
            *mut u64,
        ) -> HRESULT,
        release_buffer: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
        get_next_packet_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
    }

    struct ComPtr(*mut c_void);
    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let vtbl = *(self.0 as *mut *const ComVtbl);
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }
    unsafe impl Send for ComPtr {}

    unsafe fn com_init() -> HRESULT {
        CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32)
    }

    /// Owns the CoTaskMem-allocated mix format returned by GetMixFormat so it is
    /// freed on every error path, not only after a fully opened stream.
    struct FormatPtr(*mut WAVEFORMATEX);
    impl Drop for FormatPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CoTaskMemFree(self.0 as *const c_void) };
            }
        }
    }

    struct CaptureState {
        client: ComPtr,
        capture: ComPtr,
        _format: FormatPtr,
        channels: usize,
        rate: u32,
        is_float: bool,
        bits: u16,
    }

    unsafe impl Send for CaptureState {}

    impl Drop for CaptureState {
        fn drop(&mut self) {
            unsafe {
                let vtbl = *(self.client.0 as *mut *const AudioClientVtbl);
                let _ = ((*vtbl).stop)(self.client.0);
            }
        }
    }

    fn guid_matches(g: &GUID, d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> bool {
        g.data1 == d1 && g.data2 == d2 && g.data3 == d3 && g.data4 == d4
    }

    fn hr_ok(hr: HRESULT) -> bool {
        hr >= 0
    }

    unsafe fn open_loopback() -> Result<CaptureState, String> {
        let mut enumerator: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(
            &CLSID_MMDEVICE_ENUMERATOR,
            std::ptr::null_mut(),
            CLSCTX_ALL,
            &IID_IMMDEVICE_ENUMERATOR,
            &mut enumerator,
        );
        if !hr_ok(hr) || enumerator.is_null() {
            return Err(format!("CoCreateInstance(MMDeviceEnumerator) failed: 0x{:08x}", hr as u32));
        }
        let enumerator = ComPtr(enumerator);
        let vtbl = *(enumerator.0 as *mut *const EnumeratorVtbl);
        let mut device: *mut c_void = std::ptr::null_mut();
        // eRender = 0, eConsole = 0
        let hr = ((*vtbl).get_default_audio_endpoint)(enumerator.0, 0, 0, &mut device);
        if !hr_ok(hr) || device.is_null() {
            return Err(format!("no default playback endpoint (0x{:08x})", hr as u32));
        }
        let device = ComPtr(device);
        let dvtbl = *(device.0 as *mut *const DeviceVtbl);
        let mut client_ptr: *mut c_void = std::ptr::null_mut();
        let hr = ((*dvtbl).activate)(
            device.0,
            &IID_IAUDIO_CLIENT,
            CLSCTX_ALL,
            std::ptr::null(),
            &mut client_ptr,
        );
        if !hr_ok(hr) || client_ptr.is_null() {
            return Err(format!("IMMDevice::Activate(IAudioClient) failed: 0x{:08x}", hr as u32));
        }
        let client = ComPtr(client_ptr);
        let cvtbl = *(client.0 as *mut *const AudioClientVtbl);
        let mut fmt_ptr: *mut WAVEFORMATEX = std::ptr::null_mut();
        let hr = ((*cvtbl).get_mix_format)(client.0, &mut fmt_ptr);
        if !hr_ok(hr) || fmt_ptr.is_null() {
            return Err(format!("IAudioClient::GetMixFormat failed: 0x{:08x}", hr as u32));
        }
        let format = FormatPtr(fmt_ptr);
        let fmt = &*fmt_ptr;
        // windows-sys declares the wave-format structs as packed, so copy
        // scalar fields to locals before formatting or comparing them.
        let raw_channels = fmt.nChannels;
        let rate = fmt.nSamplesPerSec;
        let bits = fmt.wBitsPerSample;
        let tag = fmt.wFormatTag;
        let cb_size = fmt.cbSize;
        if raw_channels == 0 || rate < 8000 {
            return Err(format!(
                "invalid loopback mix format ({} channels, {} Hz)",
                raw_channels, rate
            ));
        }
        let channels = raw_channels as usize;
        let is_float = if tag == 3 {
            true
        } else if tag == 1 {
            false
        } else if tag == 0xFFFE {
            if (cb_size as usize) < 22 {
                return Err("truncated WAVEFORMATEXTENSIBLE loopback mix format".to_string());
            }
            let ext_ptr = fmt_ptr as *const WAVEFORMATEXTENSIBLE;
            let sub = std::ptr::addr_of!((*ext_ptr).SubFormat).read_unaligned();
            // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT = {00000003-0000-0010-8000-00AA00389B71}
            // KSDATAFORMAT_SUBTYPE_PCM        = {00000001-0000-0010-8000-00AA00389B71}
            if guid_matches(&sub, 3, 0, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]) {
                true
            } else if guid_matches(&sub, 1, 0, 0x0010, [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71]) {
                false
            } else {
                return Err("unsupported WAVEFORMATEXTENSIBLE loopback subformat".to_string());
            }
        } else {
            return Err(format!("unsupported loopback mix format tag {:#x}", tag));
        };
        if !((is_float && bits == 32) || (!is_float && matches!(bits, 16 | 24 | 32))) {
            return Err(format!(
                "unsupported loopback mix format (tag {:#x}, {} bits)",
                tag, bits
            ));
        }
        // Shared-mode loopback stream: buffer duration/periodicity must be 0.
        let hr = ((*cvtbl).initialize)(
            client.0,
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            0,
            0,
            fmt_ptr,
            std::ptr::null(),
        );
        if !hr_ok(hr) {
            return Err(format!("IAudioClient::Initialize(loopback) failed: 0x{:08x}", hr as u32));
        }
        let mut capture_ptr: *mut c_void = std::ptr::null_mut();
        let hr = ((*cvtbl).get_service)(client.0, &IID_IAUDIO_CAPTURE_CLIENT, &mut capture_ptr);
        if !hr_ok(hr) || capture_ptr.is_null() {
            return Err(format!("IAudioClient::GetService(IAudioCaptureClient) failed: 0x{:08x}", hr as u32));
        }
        let capture = ComPtr(capture_ptr);
        let hr = ((*cvtbl).start)(client.0);
        if !hr_ok(hr) {
            return Err(format!("IAudioClient::Start failed: 0x{:08x}", hr as u32));
        }
        Ok(CaptureState {
            client,
            capture,
            _format: format,
            channels,
            rate,
            is_float,
            bits,
        })
    }

    pub fn run_loopback(
        far_end: Arc<FarEndBuffer>,
        far_history: Arc<FarEndBuffer>,
        target_rate: Arc<AtomicU32>,
        stop: Arc<AtomicBool>,
    ) {
        let hr = unsafe { com_init() };
        if hr < 0 && hr != -2147417850 /* RPC_E_CHANGED_MODE */ {
            eprintln!(
                "[Microphone Utilities] WASAPI loopback reference unavailable: CoInitializeEx failed: 0x{:08x}.",
                hr as u32
            );
            return;
        }
        // RPC_E_CHANGED_MODE means COM was already initialized on this thread
        // with a different apartment model; only balance CoUninitialize when
        // this call actually initialized COM (S_OK or S_FALSE).
        let com_initialized = hr >= 0;
        let mut warned_unavailable = false;
        while !stop.load(Ordering::SeqCst) {
            let state = match unsafe { open_loopback() } {
                Ok(s) => {
                    warned_unavailable = false;
                    s
                }
                Err(e) => {
                    if !warned_unavailable {
                        eprintln!(
                            "[Microphone Utilities] WASAPI loopback reference unavailable: {}; echo cancellation and loopback learning use silence. Retrying every 3 seconds.",
                            e
                        );
                        warned_unavailable = true;
                    }
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                    while !stop.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                        thread::sleep(std::time::Duration::from_millis(100));
                    }
                    continue;
                }
            };
            eprintln!(
                "[Microphone Utilities] WASAPI loopback reference started ({} Hz, {} ch, {}).",
                state.rate,
                state.channels,
                if state.is_float {
                    "float32".to_string()
                } else {
                    format!("{}-bit PCM", state.bits)
                }
            );
            let mut resampler: Option<Resampler> = None;
            let mut resampler_target_rate = 0u32;
            let mut resampled: Vec<f32> = Vec::new();
            let mut mono: Vec<f32> = Vec::new();
            let mut reopen = false;
            while !stop.load(Ordering::SeqCst) && !reopen {
            let mut advanced = false;
            let cap_vtbl = unsafe { *(state.capture.0 as *mut *const CaptureClientVtbl) };
            loop {
                let mut packet: u32 = 0;
                let hr = unsafe { ((*cap_vtbl).get_next_packet_size)(state.capture.0, &mut packet) };
                if hr < 0 {
                    // Device invalidated, unplugged, or endpoint format changed:
                    // reopen the loopback stream instead of reading silence forever.
                    reopen = true;
                    break;
                }
                if packet == 0 {
                    break;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames: u32 = 0;
                let mut flags: u32 = 0;
                let mut devpos: u64 = 0;
                let mut qpcpos: u64 = 0;
                let hr = unsafe {
                    ((*cap_vtbl).get_buffer)(
                        state.capture.0,
                        &mut data,
                        &mut frames,
                        &mut flags,
                        &mut devpos,
                        &mut qpcpos,
                    )
                };
                if hr < 0 {
                    reopen = true;
                    break;
                }
                if frames == 0 {
                    unsafe {
                        let _ = ((*cap_vtbl).release_buffer)(state.capture.0, 0);
                    }
                    break;
                }
                advanced = true;
                mono.clear();
                mono.reserve(frames as usize);
                if flags & (AUDCLNT_BUFFERFLAGS_SILENT as u32) != 0 || data.is_null() {
                    mono.resize(frames as usize, 0.0);
                } else if state.is_float {
                    let ptr = data as *const f32;
                    for f in 0..frames as usize {
                        let mut sum = 0.0f32;
                        for c in 0..state.channels {
                            sum += unsafe { *ptr.add(f * state.channels + c) };
                        }
                        mono.push(sum / state.channels as f32);
                    }
                } else if state.bits == 16 {
                    let ptr = data as *const i16;
                    for f in 0..frames as usize {
                        let mut sum = 0.0f32;
                        for c in 0..state.channels {
                            sum += unsafe { *ptr.add(f * state.channels + c) } as f32 / 32768.0;
                        }
                        mono.push(sum / state.channels as f32);
                    }
                } else if state.bits == 24 {
                    let ptr = data as *const u8;
                    for f in 0..frames as usize {
                        let mut sum = 0.0f32;
                        for c in 0..state.channels {
                            let base = (f * state.channels + c) * 3;
                            let b0 = unsafe { *ptr.add(base) } as i32;
                            let b1 = unsafe { *ptr.add(base + 1) } as i32;
                            let b2 = unsafe { *ptr.add(base + 2) } as i32;
                            let v = ((b0 | (b1 << 8) | (b2 << 16)) << 8) >> 8;
                            sum += v as f32 / 8_388_608.0;
                        }
                        mono.push(sum / state.channels as f32);
                    }
                } else {
                    let ptr = data as *const i32;
                    for f in 0..frames as usize {
                        let mut sum = 0.0f32;
                        for c in 0..state.channels {
                            sum += unsafe { *ptr.add(f * state.channels + c) } as f32
                                / 2_147_483_648.0;
                        }
                        mono.push(sum / state.channels as f32);
                    }
                }
                unsafe {
                    let _ = ((*cap_vtbl).release_buffer)(state.capture.0, frames);
                }
                let want = target_rate.load(Ordering::Relaxed);
                if want < 8_000 {
                    // Input rate not published yet; do not inject native-rate
                    // samples into a buffer that will be read at another rate.
                    resampler = None;
                    resampler_target_rate = 0;
                } else if want != state.rate {
                    let need_new = resampler.is_none() || resampler_target_rate != want;
                    if need_new {
                        resampler = Some(Resampler::new(state.rate, want));
                        resampler_target_rate = want;
                        resampled.clear();
                    }
                    if let Some(r) = resampler.as_mut() {
                        r.push(&mono, &mut resampled);
                        far_end.push(&resampled);
                        far_history.push(&resampled);
                        resampled.clear();
                    }
                } else {
                    resampler = None;
                    resampler_target_rate = 0;
                    far_end.push(&mono);
                    far_history.push(&mono);
                }
            }
            if !advanced {
                thread::sleep(std::time::Duration::from_millis(10));
            }
            }
            drop(state);
            if reopen && !stop.load(Ordering::SeqCst) {
                eprintln!(
                    "[Microphone Utilities] WASAPI loopback stream interrupted; reopening in 1 second."
                );
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
                while !stop.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                    thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
        if com_initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Spawn the platform loopback capture thread. On non-Windows this returns
/// `None` (no loopback endpoint exists); echo cancellation still works when a
/// reference stream is unavailable (it passes audio through unchanged).
pub fn spawn_loopback(
    far_end: Arc<FarEndBuffer>,
    far_history: Arc<FarEndBuffer>,
    target_rate: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
) -> Option<thread::JoinHandle<()>> {
    #[cfg(windows)]
    {
        match thread::Builder::new()
            .name("mu-loopback".into())
            .spawn(move || win::run_loopback(far_end, far_history, target_rate, stop))
        {
            Ok(h) => Some(h),
            Err(e) => {
                eprintln!("[Microphone Utilities] failed to spawn loopback thread: {e}");
                None
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (far_end, far_history, target_rate, stop);
        eprintln!(
            "[Microphone Utilities] WASAPI loopback reference is only available on Windows; continuing without it."
        );
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_end_buffer_is_bounded_and_consumes_in_order() {
        // Capacity is clamped to at least 1024 samples.
        let b = FarEndBuffer::new(1);
        let samples: Vec<f32> = (1..=1100).map(|i| i as f32).collect();
        b.push(&samples);
        assert_eq!(b.len(), 1024);
        assert_eq!(b.snapshot_latest(3), vec![1098.0, 1099.0, 1100.0]);
        let mut out = [0.0; 512];
        assert_eq!(b.pop_into(&mut out), 512);
        assert_eq!(out[0], 77.0);
        assert_eq!(out[511], 588.0);
        assert_eq!(b.pop_into(&mut out), 512);
        assert_eq!(out[0], 589.0);
        assert_eq!(out[511], 1100.0);
        assert!(b.is_empty());
    }

    #[test]
    fn far_end_buffer_reports_drop_and_push_counters() {
        let b = FarEndBuffer::new(2048);
        let stats = b.stats();
        assert_eq!(stats.buffered, 0);
        assert_eq!(stats.capacity, 2048);
        assert_eq!(stats.pushed_samples, 0);
        assert_eq!(stats.dropped_samples, 0);
        assert_eq!(b.latest(), None);

        let samples: Vec<f32> = (0..3000).map(|i| i as f32).collect();
        b.push(&samples);
        let stats = b.stats();
        assert_eq!(stats.buffered, 2048);
        assert_eq!(stats.pushed_samples, 3000);
        assert_eq!(stats.dropped_samples, 952);
        assert_eq!(b.latest(), Some(2999.0));

        let drained = b.drain_to_vec(48);
        assert_eq!(drained.len(), 48);
        assert_eq!(drained[0], 952.0);
        assert_eq!(drained[47], 999.0);
        assert_eq!(b.len(), 2000);
        assert_eq!(b.drain_to_vec(0).len(), 0);
        b.clear();
        assert!(b.is_empty());
        // Lifetime counters survive clear().
        assert_eq!(b.stats().pushed_samples, 3000);
        assert_eq!(b.stats().dropped_samples, 952);

        // Non-finite reference samples are stored as silence, never poisoning AEC.
        b.push(&[f32::NAN, f32::INFINITY, 0.25]);
        assert_eq!(b.snapshot_latest(3), vec![0.0, 0.0, 0.25]);
    }

    #[cfg(not(windows))]
    #[test]
    fn spawn_loopback_is_unavailable_off_windows() {
        let far = Arc::new(FarEndBuffer::new(1024));
        let hist = Arc::new(FarEndBuffer::new(1024));
        let rate = Arc::new(AtomicU32::new(48000));
        let stop = Arc::new(AtomicBool::new(false));
        assert!(spawn_loopback(far, hist, rate, stop).is_none());
    }

    #[test]
    fn loopback_learning_adds_not_me_frames_from_tone() {
        let mut profile = VoiceProfile::default();
        let rate = 16_000u32;
        let samples: Vec<f32> = (0..rate as usize)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / rate as f32).sin())
            .collect();
        assert!(block_rms_dbfs(&samples) > -30.0);
        let added = learn_not_me_from_samples(&mut profile, &samples, rate, 12);
        assert!(added > 0 && added <= 12, "added {added}");
        assert_eq!(profile.not_me_count, added);
        // Empty / silent input adds nothing.
        let mut untouched = VoiceProfile::default();
        assert_eq!(learn_not_me_from_samples(&mut untouched, &[], rate, 10), 0);
        assert_eq!(learn_not_me_from_samples(&mut untouched, &[0.0; 4000], rate, 10), 0);
    }
}
