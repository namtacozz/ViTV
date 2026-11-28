use std::env;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
use windows_sys::Win32::Media::Audio::{
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
    waveOutWrite, PlaySoundW, CALLBACK_NULL, HWAVEOUT, SND_ASYNC, SND_MEMORY, SND_NODEFAULT,
    WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcessToken, CREATE_NO_WINDOW,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{SetProcessDPIAware, SW_SHOWNORMAL};

use crate::config::SoundPreset;

const TASK_NAME: &str = "ViTV_AutoStart";
const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "ViTV";
const PERSONALIZE_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
const APPS_USE_LIGHT_THEME: &str = "AppsUseLightTheme";

const SAMPLE_RATE: u32 = 22_050;
const MMSYSERR_NOERROR: u32 = 0;
const AUDIO_IDLE_CLOSE_SECS: u64 = 30;

static PCM_CACHE: [OnceLock<Vec<i16>>; 12] = [
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
];

static WAV_FALLBACK_CACHE: [OnceLock<Vec<u8>>; 12] = [
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
    OnceLock::new(),
];

static AUDIO_WORKER_TX: OnceLock<Sender<(SoundPreset, bool)>> = OnceLock::new();

pub(crate) fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Enable Per-Monitor V2 DPI awareness for crisp rendering on high-DPI displays.
pub fn enable_dpi_awareness() {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            let _ = SetProcessDPIAware();
        }
    }
}

/// Returns `true` if the current process is running with administrator privileges.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// Relaunch the current executable elevated via Windows UAC (`runas`).
pub fn relaunch_as_admin() -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| format!("Cannot locate current executable: {e}"))?;
    let exe_str = exe.to_string_lossy().to_string();

    let args: Vec<String> = env::args()
        .skip(1)
        .map(|arg| {
            if arg.contains(' ') || arg.contains('"') {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg
            }
        })
        .collect();
    let args_str = args.join(" ");

    let verb_w = to_wide_null("runas");
    let exe_w = to_wide_null(&exe_str);
    let args_w = if args_str.is_empty() {
        None
    } else {
        Some(to_wide_null(&args_str))
    };

    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            verb_w.as_ptr(),
            exe_w.as_ptr(),
            args_w.as_ref().map_or(null(), |v| v.as_ptr()),
            null(),
            SW_SHOWNORMAL,
        )
    };

    if (result as isize) > 32 {
        Ok(())
    } else {
        Err(format!(
            "Failed to request administrator elevation (ShellExecuteW code {})",
            result as isize
        ))
    }
}

/// Configure Windows logon autostart.
///
/// - `enabled && as_admin`: registers Task Scheduler task `ViTV_AutoStart` with `/RL HIGHEST /SC ONLOGON`
///   and removes any HKCU Run entry so ViTV starts elevated without a UAC prompt.
/// - `enabled && !as_admin`: removes any Task Scheduler task and sets `HKCU\...\Run\ViTV`.
/// - `!enabled`: removes both the Task Scheduler task and the HKCU Run entry.
pub fn set_startup(enabled: bool, as_admin: bool) -> Result<(), String> {
    if !enabled {
        let _ = delete_scheduled_task();
        let _ = delete_run_registry_value();
        return Ok(());
    }

    let exe = env::current_exe().map_err(|e| format!("Cannot locate current executable: {e}"))?;
    let exe_cmd = format!("\"{}\"", exe.to_string_lossy());

    if as_admin {
        let _ = delete_run_registry_value();
        create_elevated_scheduled_task(&exe_cmd)?;
        Ok(())
    } else {
        let _ = delete_scheduled_task();
        set_run_registry_value(&exe_cmd)?;
        Ok(())
    }
}

fn create_elevated_scheduled_task(exe_cmd: &str) -> Result<(), String> {
    let output = Command::new("schtasks.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "/Create",
            "/F",
            "/TN",
            TASK_NAME,
            "/TR",
            exe_cmd,
            "/SC",
            "ONLOGON",
            "/RL",
            "HIGHEST",
        ])
        .output()
        .map_err(|e| format!("Failed to invoke schtasks.exe: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        Err(format!("schtasks /Create failed: {detail}"))
    }
}

fn delete_scheduled_task() -> Result<(), String> {
    let output = Command::new("schtasks.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/Delete", "/F", "/TN", TASK_NAME])
        .output()
        .map_err(|e| format!("Failed to invoke schtasks.exe: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        Err("Scheduled task not present or could not be removed".to_string())
    }
}

fn set_run_registry_value(exe_cmd: &str) -> Result<(), String> {
    let subkey_w = to_wide_null(RUN_SUBKEY);
    let value_name_w = to_wide_null(RUN_VALUE_NAME);
    let data_w = to_wide_null(exe_cmd);

    unsafe {
        let mut hkey: HKEY = null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            null(),
            &mut hkey,
            null_mut(),
        );
        if status != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW failed with code {status}"));
        }

        let byte_len = (data_w.len() * std::mem::size_of::<u16>()) as u32;
        let set_status = RegSetValueExW(
            hkey,
            value_name_w.as_ptr(),
            0,
            REG_SZ,
            data_w.as_ptr().cast(),
            byte_len,
        );
        RegCloseKey(hkey);

        if set_status != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW failed with code {set_status}"));
        }
    }
    Ok(())
}

fn delete_run_registry_value() -> Result<(), String> {
    let subkey_w = to_wide_null(RUN_SUBKEY);
    let value_name_w = to_wide_null(RUN_VALUE_NAME);

    unsafe {
        let mut hkey: HKEY = null_mut();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey_w.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return Ok(());
        }
        let _ = RegDeleteValueW(hkey, value_name_w.as_ptr());
        RegCloseKey(hkey);
    }
    Ok(())
}

/// Returns `true` when Windows is configured to use dark app mode (`AppsUseLightTheme == 0`).
pub fn is_system_dark_mode() -> bool {
    let subkey_w = to_wide_null(PERSONALIZE_SUBKEY);
    let value_w = to_wide_null(APPS_USE_LIGHT_THEME);

    unsafe {
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut val_type: u32 = 0;
        let mut data: u32 = 1;
        let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
        let status = RegQueryValueExW(
            hkey,
            value_w.as_ptr(),
            null_mut(),
            &mut val_type,
            (&mut data as *mut u32).cast(),
            &mut data_len,
        );
        RegCloseKey(hkey);
        status == ERROR_SUCCESS && val_type == REG_DWORD && data == 0
    }
}

/// Play one of the 6 cozy in-memory DSP synthesized toggle sounds with <5ms latency.
/// Uses a warm persistent WinMM `waveOutOpen` worker thread (auto-closing after 30s idle)
/// so rapid toggles interrupt cleanly via `waveOutReset` without audio endpoint cold-start lag.
/// Falls back to `PlaySoundW` only if `waveOutOpen` fails.
pub fn play_toggle_sound(vn: bool, preset: SoundPreset) {
    let tx = AUDIO_WORKER_TX.get_or_init(spawn_audio_worker);
    if tx.send((preset, vn)).is_err() {
        play_sound_fallback(preset, vn);
    }
}

fn spawn_audio_worker() -> Sender<(SoundPreset, bool)> {
    let (tx, rx) = mpsc::channel::<(SoundPreset, bool)>();
    let _ = thread::Builder::new()
        .name("vitv-audio".to_string())
        .spawn(move || {
            let mut device: Option<HWAVEOUT> = None;
            let mut active: Option<(Box<WAVEHDR>, Vec<i16>)> = None;
            let idle_timeout = Duration::from_secs(AUDIO_IDLE_CLOSE_SECS);

            loop {
                let first = match device {
                    Some(_) => match rx.recv_timeout(idle_timeout) {
                        Ok(req) => req,
                        Err(RecvTimeoutError::Timeout) => {
                            if let Some(hwo) = device.take() {
                                close_wave_device(hwo, &mut active);
                            }
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    },
                    None => match rx.recv() {
                        Ok(req) => req,
                        Err(_) => break,
                    },
                };

                // Coalesce burst triggers so rapid toggles always play the latest state cleanly.
                let mut latest = first;
                while let Ok(newer) = rx.try_recv() {
                    latest = newer;
                }
                let (preset, vn) = latest;

                if device.is_none() {
                    device = open_wave_device();
                }

                let Some(hwo) = device else {
                    play_sound_fallback(preset, vn);
                    continue;
                };

                if !write_pcm_to_device(hwo, &mut active, preset, vn) {
                    // Device may have been invalidated (e.g. default audio output changed); reopen once.
                    close_wave_device(hwo, &mut active);
                    device = open_wave_device();
                    let played = device
                        .map(|new_hwo| write_pcm_to_device(new_hwo, &mut active, preset, vn))
                        .unwrap_or(false);
                    if !played {
                        play_sound_fallback(preset, vn);
                    }
                }
            }

            if let Some(hwo) = device.take() {
                close_wave_device(hwo, &mut active);
            }
        });
    tx
}

fn open_wave_device() -> Option<HWAVEOUT> {
    let wfx = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };

    let mut hwo: HWAVEOUT = null_mut();
    let res = unsafe {
        waveOutOpen(
            &mut hwo,
            WAVE_MAPPER,
            &wfx,
            0,
            0,
            CALLBACK_NULL,
        )
    };
    if res == MMSYSERR_NOERROR && !hwo.is_null() {
        Some(hwo)
    } else {
        None
    }
}

fn release_active_header(hwo: HWAVEOUT, active: &mut Option<(Box<WAVEHDR>, Vec<i16>)>) {
    if let Some((mut hdr, _buf)) = active.take() {
        unsafe {
            let _ = waveOutReset(hwo);
            let _ = waveOutUnprepareHeader(
                hwo,
                hdr.as_mut() as *mut WAVEHDR,
                std::mem::size_of::<WAVEHDR>() as u32,
            );
        }
    }
}

fn close_wave_device(hwo: HWAVEOUT, active: &mut Option<(Box<WAVEHDR>, Vec<i16>)>) {
    release_active_header(hwo, active);
    unsafe {
        let _ = waveOutClose(hwo);
    }
}

fn write_pcm_to_device(
    hwo: HWAVEOUT,
    active: &mut Option<(Box<WAVEHDR>, Vec<i16>)>,
    preset: SoundPreset,
    vn: bool,
) -> bool {
    release_active_header(hwo, active);

    let pcm = cached_pcm_samples(preset, vn).to_vec();
    let byte_len = (pcm.len() * std::mem::size_of::<i16>()) as u32;
    let mut hdr = Box::new(WAVEHDR {
        lpData: pcm.as_ptr() as *mut u8,
        dwBufferLength: byte_len,
        dwBytesRecorded: 0,
        dwUser: 0,
        dwFlags: 0,
        dwLoops: 0,
        lpNext: null_mut(),
        reserved: 0,
    });

    let hdr_size = std::mem::size_of::<WAVEHDR>() as u32;
    let prep = unsafe { waveOutPrepareHeader(hwo, hdr.as_mut() as *mut WAVEHDR, hdr_size) };
    if prep != MMSYSERR_NOERROR {
        return false;
    }

    let write = unsafe { waveOutWrite(hwo, hdr.as_mut() as *mut WAVEHDR, hdr_size) };
    if write != MMSYSERR_NOERROR {
        unsafe {
            let _ = waveOutUnprepareHeader(hwo, hdr.as_mut() as *mut WAVEHDR, hdr_size);
        }
        return false;
    }

    *active = Some((hdr, pcm));
    true
}

fn play_sound_fallback(preset: SoundPreset, vn: bool) {
    let slot = preset_cache_index(preset, vn);
    let wav = WAV_FALLBACK_CACHE[slot].get_or_init(|| synthesize_preset_wav(preset, vn));
    unsafe {
        PlaySoundW(
            wav.as_ptr().cast(),
            null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

fn preset_cache_index(preset: SoundPreset, vn: bool) -> usize {
    let base = match preset {
        SoundPreset::Woodblock => 0,
        SoundPreset::Kalimba => 1,
        SoundPreset::TeacupBell => 2,
        SoundPreset::SoftPop => 3,
        SoundPreset::CreamyThock => 4,
        SoundPreset::PaperFlip => 5,
    };
    base * 2 + usize::from(vn)
}

fn cached_pcm_samples(preset: SoundPreset, vn: bool) -> &'static [i16] {
    let slot = preset_cache_index(preset, vn);
    PCM_CACHE[slot].get_or_init(|| {
        let floats = synthesize_preset_samples(preset, vn);
        floats
            .into_iter()
            .map(|s| (s.clamp(-0.95, 0.95) * i16::MAX as f32).round() as i16)
            .collect()
    })
}

fn synthesize_preset_samples(preset: SoundPreset, vn: bool) -> Vec<f32> {
    match preset {
        SoundPreset::Woodblock => synth_woodblock(vn),
        SoundPreset::Kalimba => synth_kalimba(vn),
        SoundPreset::TeacupBell => synth_teacup_bell(vn),
        SoundPreset::SoftPop => synth_soft_pop(vn),
        SoundPreset::CreamyThock => synth_creamy_thock(vn),
        SoundPreset::PaperFlip => synth_paper_flip(vn),
    }
}

fn synthesize_preset_wav(preset: SoundPreset, vn: bool) -> Vec<u8> {
    let pcm = cached_pcm_samples(preset, vn);
    encode_pcm_i16_wav(pcm)
}

fn encode_pcm_i16_wav(samples: &[i16]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        wav.extend_from_slice(&s.to_le_bytes());
    }
    wav
}

/// Smooth click-free cosine fade-in and fade-out applied to any buffer.
fn apply_edge_fades(buf: &mut [f32], fade_in_ms: f32, fade_out_ms: f32) {
    let sr = SAMPLE_RATE as f32;
    let fi = ((fade_in_ms * sr / 1000.0) as usize).min(buf.len() / 2);
    let fo = ((fade_out_ms * sr / 1000.0) as usize).min(buf.len() / 2);
    for (i, sample) in buf.iter_mut().take(fi).enumerate() {
        let t = i as f32 / fi.max(1) as f32;
        let w = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
        *sample *= w;
    }
    let len = buf.len();
    for i in 0..fo {
        let t = i as f32 / fo.max(1) as f32;
        let w = 0.5 + 0.5 * (std::f32::consts::PI * t).cos();
        buf[len - fo + i] *= w;
    }
}

/// Deterministic xorshift32 noise in [-1.0, 1.0].
fn next_noise(state: &mut u32) -> f32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32 / u32::MAX as f32) * 2.0 - 1.0
}

/// 1. Woodblock: warm hollow wooden marimba knock.
fn synth_woodblock(vn: bool) -> Vec<f32> {
    let sr = SAMPLE_RATE as f32;
    let n = (sr * 0.085) as usize;
    let mut out = vec![0.0f32; n];
    let f0 = if vn { 760.0 } else { 520.0 };
    let tau = std::f32::consts::TAU;
    let mut p1 = 0.0f32;
    let mut p2 = 0.0f32;
    let mut p3 = 0.0f32;

    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let pitch_env = 1.0 + 0.06 * (-t * 140.0).exp();
        p1 += tau * (f0 * pitch_env) / sr;
        p2 += tau * (f0 * 2.756 * pitch_env) / sr;
        p3 += tau * (f0 * 1.50 * pitch_env) / sr;

        let body = p1.sin() * (-t * 48.0).exp();
        let overtone = p2.sin() * (-t * 115.0).exp() * 0.24;
        let mallet = p3.sin() * (-t * 240.0).exp() * 0.20;
        *slot = (body + overtone + mallet) * 0.28;
    }
    apply_edge_fades(&mut out, 1.5, 10.0);
    out
}

/// 2. Kalimba: gentle warm two-note thumb-piano pluck.
fn synth_kalimba(vn: bool) -> Vec<f32> {
    let sr = SAMPLE_RATE as f32;
    let n = (sr * 0.165) as usize;
    let mut out = vec![0.0f32; n];
    let (f_a, f_b) = if vn {
        (587.33, 880.0)
    } else {
        (659.25, 493.88)
    };
    let tau = std::f32::consts::TAU;
    let delay_b = (sr * 0.036) as usize;

    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let a = (tau * f_a * t).sin() * (-t * 24.0).exp()
            + (tau * f_a * 2.0 * t).sin() * (-t * 46.0).exp() * 0.22
            + (tau * f_a * 3.0 * t).sin() * (-t * 85.0).exp() * 0.08;

        let b = if i >= delay_b {
            let tb = (i - delay_b) as f32 / sr;
            let attack_b = (tb / 0.004).min(1.0);
            attack_b
                * ((tau * f_b * tb).sin() * (-tb * 22.0).exp()
                    + (tau * f_b * 2.0 * tb).sin() * (-tb * 44.0).exp() * 0.20
                    + (tau * f_b * 3.0 * tb).sin() * (-tb * 80.0).exp() * 0.07)
        } else {
            0.0
        };

        *slot = (a * 0.55 + b * 0.65) * 0.24;
    }
    apply_edge_fades(&mut out, 2.5, 18.0);
    out
}

/// 3. TeacupBell: delicate ceramic/porcelain clink with airy shimmer.
fn synth_teacup_bell(vn: bool) -> Vec<f32> {
    let sr = SAMPLE_RATE as f32;
    let n = (sr * 0.175) as usize;
    let mut out = vec![0.0f32; n];
    let f0 = if vn { 1318.5 } else { 987.77 };
    let tau = std::f32::consts::TAU;

    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let p1 = (tau * f0 * t).sin() * (-t * 22.0).exp();
        let p2 = (tau * f0 * 2.31 * t).sin() * (-t * 38.0).exp() * 0.24;
        let p3 = (tau * f0 * 3.84 * t).sin() * (-t * 72.0).exp() * 0.10;
        let clink = (tau * f0 * 1.48 * t).sin() * (-t * 160.0).exp() * 0.16;
        *slot = (p1 + p2 + p3 + clink) * 0.22;
    }
    apply_edge_fades(&mut out, 1.8, 22.0);
    out
}

/// 4. SoftPop: rounded cozy water-drop / bubble pop.
fn synth_soft_pop(vn: bool) -> Vec<f32> {
    let sr = SAMPLE_RATE as f32;
    let n = (sr * 0.085) as usize;
    let mut out = vec![0.0f32; n];
    let (f_start, f_end): (f32, f32) = if vn { (340.0, 840.0) } else { (560.0, 290.0) };
    let tau = std::f32::consts::TAU;
    let mut phase = 0.0f32;

    for (i, slot) in out.iter_mut().enumerate() {
        let u = i as f32 / n.max(1) as f32;
        let ratio = (f_end / f_start).powf(u.powf(0.75));
        let freq = f_start * ratio;
        phase += tau * freq / sr;

        let env = (std::f32::consts::PI * u).sin().powf(1.3) * (-u * 2.2).exp();
        *slot = (phase.sin() * 0.9 + (phase * 2.0).sin() * 0.1) * env * 0.32;
    }
    apply_edge_fades(&mut out, 2.0, 8.0);
    out
}

/// 5. CreamyThock: lubed PBT mechanical keycap creamy thock.
fn synth_creamy_thock(vn: bool) -> Vec<f32> {
    let sr = SAMPLE_RATE as f32;
    let n = (sr * 0.075) as usize;
    let mut out = vec![0.0f32; n];
    let (body_hi, body_lo, click_hz) = if vn {
        (270.0, 140.0, 1850.0)
    } else {
        (205.0, 105.0, 1380.0)
    };
    let tau = std::f32::consts::TAU;
    let mut p_body = 0.0f32;
    let mut p_click = 0.0f32;
    let mut rng: u32 = if vn { 0x5649_5456 } else { 0x454E_5456 };
    let mut lp = 0.0f32;

    for (i, slot) in out.iter_mut().enumerate() {
        let t = i as f32 / sr;
        let body_hz = body_lo + (body_hi - body_lo) * (-t * 95.0).exp();
        p_body += tau * body_hz / sr;
        p_click += tau * click_hz / sr;

        let raw_n = next_noise(&mut rng);
        lp += 0.22 * (raw_n - lp);

        let thump = p_body.sin() * (-t * 58.0).exp() * 0.78;
        let mid_knock = (p_body * 2.15).sin() * (-t * 110.0).exp() * 0.28;
        let pbt_click = p_click.sin() * (-t * 280.0).exp() * 0.22;
        let housing_noise = lp * (-t * 190.0).exp() * 0.35;

        *slot = (thump + mid_knock + pbt_click + housing_noise) * 0.34;
    }
    apply_edge_fades(&mut out, 1.0, 10.0);
    out
}

/// 6. PaperFlip: soft cozy notebook page swish using resonant filtered noise.
fn synth_paper_flip(vn: bool) -> Vec<f32> {
    let sr = SAMPLE_RATE as f32;
    let n = (sr * 0.115) as usize;
    let mut out = vec![0.0f32; n];
    let mut rng: u32 = if vn { 0xA5C3_1927 } else { 0x71E9_4B3D };
    let mut lp1 = 0.0f32;
    let mut lp2 = 0.0f32;
    let mut hp_prev_in = 0.0f32;
    let mut hp_prev_out = 0.0f32;

    for (i, slot) in out.iter_mut().enumerate() {
        let u = i as f32 / n.max(1) as f32;
        let cutoff = if vn {
            950.0 + 1750.0 * u
        } else {
            1900.0 - 1100.0 * u
        };
        let alpha = (std::f32::consts::TAU * cutoff / sr).clamp(0.05, 0.78);

        let noise = next_noise(&mut rng);
        let hp = 0.86 * (hp_prev_out + noise - hp_prev_in);
        hp_prev_in = noise;
        hp_prev_out = hp;

        lp1 += alpha * (hp - lp1);
        lp2 += alpha * (lp1 - lp2);

        let env = (u / 0.32).min(1.0).powf(1.2) * (1.0 - u).powf(1.65);
        *slot = lp2 * env * 0.42;
    }
    apply_edge_fades(&mut out, 3.0, 14.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_sound_presets_synthesize_valid_distinct_wavs() {
        let presets = [
            SoundPreset::Woodblock,
            SoundPreset::Kalimba,
            SoundPreset::TeacupBell,
            SoundPreset::SoftPop,
            SoundPreset::CreamyThock,
            SoundPreset::PaperFlip,
        ];
        for preset in presets {
            let vn = synthesize_preset_wav(preset, true);
            let en = synthesize_preset_wav(preset, false);
            assert!(vn.len() > 44);
            assert!(en.len() > 44);
            assert_eq!(&vn[0..4], b"RIFF");
            assert_eq!(&vn[8..12], b"WAVE");
            assert_eq!(&vn[36..40], b"data");
            assert_eq!(&en[0..4], b"RIFF");
            assert_ne!(vn, en, "VN and EN sounds must differ for {preset:?}");
        }
    }
}
