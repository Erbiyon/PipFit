use std::collections::HashSet;
use std::mem::size_of;

use tracing::{debug, info, warn};

/// Dispatches a non-focus-stealing global media Play/Pause key event (`VK_MEDIA_PLAY_PAUSE`)
/// to toggle media playback cleanly without injecting JS into YouTube.
#[cfg(windows)]
pub fn toggle_play_pause() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, VK_MEDIA_PLAY_PAUSE,
    };

    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MEDIA_PLAY_PAUSE,
                    wScan: 0,
                    dwFlags: KEYEVENTF_EXTENDEDKEY,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MEDIA_PLAY_PAUSE,
                    wScan: 0,
                    dwFlags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];

    // SAFETY: `inputs` is a valid fixed-size array of `INPUT` structs.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        warn!(sent, "SendInput did not deliver full media play/pause sequence");
    } else {
        debug!("sent VK_MEDIA_PLAY_PAUSE");
    }
}

#[cfg(not(windows))]
pub fn toggle_play_pause() {}

/// Adjusts the WASAPI per-application audio volume (`ISimpleAudioVolume`) for all audio sessions
/// belonging to `pipfit.exe` and its descendant `msedgewebview2.exe` processes.
#[cfg(windows)]
pub fn adjust_pipfit_volume(delta: f32) {
    use windows::Win32::Media::Audio::{
        eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows_core::Interface;

    let pid_set = collect_process_tree_pids(std::process::id());
    if pid_set.is_empty() {
        return;
    }

    // SAFETY: COM is initialized per-thread; CoUninitialize is only called if CoInitializeEx
    // succeeded on this call (not on RPC_E_CHANGED_MODE).
    unsafe {
        let com_hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = com_hr.is_ok();

        let result = (|| -> windows_core::Result<()> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let session_mgr: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = session_mgr.GetSessionEnumerator()?;
            let count = sessions.GetCount()?;

            let mut adjusted = 0u32;
            for idx in 0..count {
                let Ok(ctrl) = sessions.GetSession(idx) else {
                    continue;
                };
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(session_pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if !pid_set.contains(&session_pid) {
                    continue;
                }
                if let Ok(simple_vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    if let Ok(current) = simple_vol.GetMasterVolume() {
                        let next = (current + delta).clamp(0.0, 1.0);
                        if simple_vol.SetMasterVolume(next, std::ptr::null()).is_ok() {
                            adjusted += 1;
                            info!(
                                pid = session_pid,
                                volume_pct = (next * 100.0).round() as u32,
                                "adjusted PipFit WASAPI session volume"
                            );
                        }
                    }
                }
            }

            if adjusted == 0 {
                debug!("no active PipFit WASAPI audio session found to adjust");
            }
            Ok(())
        })();

        if let Err(err) = result {
            warn!(error = %err, "WASAPI volume adjustment failed");
        }

        if should_uninit {
            CoUninitialize();
        }
    }
}

#[cfg(not(windows))]
pub fn adjust_pipfit_volume(_delta: f32) {}

#[cfg(windows)]
fn collect_process_tree_pids(root_pid: u32) -> HashSet<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut pids = HashSet::new();
    pids.insert(root_pid);

    // SAFETY: Snapshot handle is closed before returning.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };

        let mut pairs = Vec::new();
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);

        // Expand descendant tree iteratively (covers pipfit -> msedgewebview2 -> utility/audio).
        loop {
            let mut added = false;
            for &(pid, ppid) in &pairs {
                if pids.contains(&ppid) && pids.insert(pid) {
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
    }

    pids
}
