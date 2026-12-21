use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::voice_mute::MuteGuard;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub type Health = Arc<AtomicBool>;
type Queue = Arc<Mutex<VecDeque<f32>>>;

struct Sink {
    _stream: cpal::Stream,
    /// 打开时用的路由（端点 + 虚拟音频开关），变了就重开
    route: String,
    name: String,
    rate: u32,
    queue: Queue,
    healthy: Health,
    converter: Resampler,
}

// Preserve fractional position and the boundary sample across BLE packets.
#[derive(Default)]
struct Resampler {
    offset: i64,
    previous: Option<f32>,
}

impl Resampler {
    fn append(&mut self, samples: &[i16], source: u32, output: u32, queue: &mut VecDeque<f32>) {
        if source == output {
            queue.extend(samples.iter().map(|&sample| f32::from(sample) / 32768.0));
            return;
        }
        let output = i64::from(output);
        for &sample in samples {
            let sample = f32::from(sample) / 32768.0;
            let previous = *self.previous.get_or_insert(sample);
            while self.offset < output {
                let fraction = self.offset as f32 / output as f32;
                queue.push_back(previous + (sample - previous) * fraction);
                self.offset += i64::from(source);
            }
            self.offset -= output;
            self.previous = Some(sample);
        }
    }
}

enum Message {
    Prepare {
        guard_mute: bool,
        reply: mpsc::Sender<Result<(String, Health), String>>,
    },
    Samples(Vec<i16>, u32),
    Finish(bool, mpsc::Sender<()>),
}

fn sender() -> &'static SyncSender<Message> {
    static SENDER: OnceLock<SyncSender<Message>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(64);
        std::thread::spawn(move || {
            let mut sink: Option<Sink> = None;
            let mut guard: Option<MuteGuard> = None;
            let mut next_check = Instant::now();
            loop {
                let message = match rx.recv_timeout(next_check.saturating_duration_since(Instant::now())) {
                    Ok(message) => Some(message),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                match message {
                    Some(Message::Prepare { guard_mute, reply }) => {
                        guard = None;
                        let route = desired_route();
                        let stale = sink
                            .as_ref()
                            .is_some_and(|s| s.route != route || !s.healthy.load(Ordering::Relaxed));
                        if sink.is_none() || stale {
                            sink = None;
                            match open() {
                                Ok(opened) => sink = Some(opened),
                                Err(error) => { let _ = reply.send(Err(error)); continue; }
                            }
                        }
                        let sink = sink.as_mut().unwrap();
                        sink.queue.lock().unwrap().clear();
                        sink.converter = Resampler::default();
                        if guard_mute {
                            match MuteGuard::prepare(&sink.name) {
                                Ok(Some(armed)) => guard = Some(armed),
                                Ok(None) => eprintln!("[voxline] voice mute guard not armed: no unique, initially unmuted playback session"),
                                Err(error) => eprintln!("[voxline] voice mute guard unavailable: {error}"),
                            }
                        }
                        if reply.send(Ok((sink.name.clone(), sink.healthy.clone()))).is_err() {
                            guard = None;
                        }
                        next_check = Instant::now();
                    }
                    Some(Message::Samples(samples, source)) => {
                        if let Some(sink) = sink.as_mut() {
                            let mut queue = sink.queue.lock().unwrap();
                            sink.converter.append(&samples, source, sink.rate, &mut queue);
                            let excess = queue.len().saturating_sub(sink.rate as usize / 2);
                            queue.drain(..excess);
                        }
                    }
                    Some(Message::Finish(drain, reply)) => {
                        guard = None;
                        if let Some(sink) = sink.as_mut() {
                            if drain {
                                let deadline = Instant::now() + Duration::from_millis(120);
                                while !sink.queue.lock().unwrap().is_empty() && Instant::now() < deadline {
                                    std::thread::sleep(Duration::from_millis(5));
                                }
                            }
                            sink.queue.lock().unwrap().clear();
                        }
                        let _ = reply.send(());
                    }
                    None => {}
                }
                if Instant::now() >= next_check {
                    if let Some(armed) = &guard {
                        match armed.restore_if_muted() {
                            Ok(true) => eprintln!("[voxline] restored own virtual-cable playback session after external mute"),
                            Ok(false) => {}
                            Err(error) => { eprintln!("[voxline] voice mute guard stopped: {error}"); guard = None; }
                        }
                    }
                    next_check = Instant::now() + Duration::from_millis(50);
                }
            }
        });
        tx
    })
}

/// 当前设置对应的路由标识：换了端点/开关就重开播放流。
fn desired_route() -> String {
    let settings = crate::commands::kd_get_app_settings();
    let preferred = settings
        .get("voice_output_device")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let virtual_audio = settings
        .get("voice_virtual_audio")
        .and_then(|value| value.as_bool())
        .unwrap_or(true);
    format!("{preferred}|{virtual_audio}")
}

fn open() -> Result<Sink, String> {
    let (device, name) = cable_render()?.ok_or("未找到虚拟声卡播放端 CABLE Input，未启动听写")?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("读取虚拟声卡格式失败：{e}"))?;
    let channels = config.channels() as usize;
    let queue: Queue = Arc::new(Mutex::new(VecDeque::new()));
    let healthy = Arc::new(AtomicBool::new(true));
    let format = config.sample_format();
    let config: cpal::StreamConfig = config.into();
    let stream = match format {
        cpal::SampleFormat::F32 => {
            build::<f32>(&device, &config, channels, queue.clone(), healthy.clone())
        }
        cpal::SampleFormat::I16 => {
            build::<i16>(&device, &config, channels, queue.clone(), healthy.clone())
        }
        cpal::SampleFormat::U16 => {
            build::<u16>(&device, &config, channels, queue.clone(), healthy.clone())
        }
        _ => return Err(format!("不支持的虚拟声卡格式：{format:?}")),
    }
    .map_err(|e| format!("打开虚拟声卡播放流失败：{e}"))?;
    stream
        .play()
        .map_err(|e| format!("启动虚拟声卡播放流失败：{e}"))?;
    eprintln!(
        "[voxline] voice sink ready: {name}, {} Hz, {channels} channels",
        config.sample_rate.0
    );
    Ok(Sink {
        _stream: stream,
        route: desired_route(),
        name,
        queue,
        healthy,
        rate: config.sample_rate.0,
        converter: Resampler::default(),
    })
}

fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    queue: Queue,
    healthy: Health,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let mut queue = queue.lock().unwrap();
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(queue.pop_front().unwrap_or(0.0)));
            }
        },
        move |error| {
            healthy.store(false, Ordering::Relaxed);
            eprintln!("[voxline] voice playback failed: {error}");
        },
        None,
    )
}

pub fn prepare(guard_mute: bool) -> Result<(String, Health), String> {
    let (reply, rx) = mpsc::channel();
    sender()
        .try_send(Message::Prepare { guard_mute, reply })
        .map_err(|e| format!("音频线程不可用：{e}"))?;
    rx.recv_timeout(Duration::from_secs(4))
        .map_err(|e| format!("等待虚拟声卡失败：{e}"))?
}

pub fn push(samples: Vec<i16>, rate: u32) -> Result<(), String> {
    sender()
        .try_send(Message::Samples(samples, rate))
        .map_err(|e| format!("音频写入失败：{e}"))
}

pub fn finish(drain: bool) {
    let (tx, rx) = mpsc::channel();
    if sender().try_send(Message::Finish(drain, tx)).is_ok() {
        let _ = rx.recv_timeout(Duration::from_millis(150));
    }
}

/// 播放端选择：优先用设置里指定的输出端点；没有就按「虚拟音频」开关
/// 走 VB-CABLE（CABLE Input）或系统默认输出。
fn cable_render() -> Result<Option<(cpal::Device, String)>, String> {
    let settings = crate::commands::kd_get_app_settings();
    let preferred = settings
        .get("voice_output_device")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let virtual_audio = settings
        .get("voice_virtual_audio")
        .and_then(|value| value.as_bool())
        .unwrap_or(true);

    let mut devices: Vec<(cpal::Device, String)> = cpal::default_host()
        .output_devices()
        .map_err(|e| e.to_string())?
        .filter_map(|device| device.name().ok().map(|name| (device, name)))
        .collect();

    if !preferred.is_empty() {
        if let Some(index) = devices.iter().position(|(_, name)| *name == preferred) {
            return Ok(Some(devices.swap_remove(index)));
        }
    }
    if virtual_audio {
        if let Some(index) = devices
            .iter()
            .position(|(_, name)| name.to_ascii_lowercase().contains("cable input"))
        {
            return Ok(Some(devices.swap_remove(index)));
        }
        // 当前没有可用的 CABLE Input（未安装、被禁用或驱动未就绪）：
        // 临时退到普通播放设备，至少能听到声音（应用拿不到虚拟麦克风输入）。
        eprintln!("[voxline] 未检测到可用的 CABLE Input，临时回退到普通播放设备");
    }
    Ok(devices.into_iter().next())
}

/// VB-CABLE 是否安装 / 当前是否可用（不受远程桌面会话影响）。
pub fn virtual_cable_state() -> (bool, bool) {
    let (session_render, _) = {
        let render = cable_render_session_only();
        (render.is_some(), render)
    };
    let (installed, active) = registry_cable();
    (installed || session_render, active || session_render)
}

fn cable_render_session_only() -> Option<String> {
    cpal::default_host()
        .output_devices()
        .ok()?
        .filter_map(|device| device.name().ok())
        .find(|name| name.to_ascii_lowercase().contains("cable input"))
}

/// 系统里所有可用的播放设备名。
pub fn output_devices() -> Vec<String> {
    cpal::default_host()
        .output_devices()
        .map(|devices| devices.filter_map(|device| device.name().ok()).collect())
        .unwrap_or_default()
}

/// 从注册表的音频端点表里找 VB-CABLE。
///
/// cpal 只能看到「当前会话里活的」设备：远程桌面会话、设备被禁用时
/// 都看不到它，但驱动其实是装着的。注册表里 `MMDevices\Audio\Render`
/// 记录了所有装过的播放端点，用它的 FriendlyName 判断是否安装过，
/// 用 DeviceState 判断当前是否可用。
fn registry_cable() -> (bool, bool) {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_DWORD, REG_SZ,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn read_string(key: HKEY, name: &str) -> Option<String> {
        let name = wide(name);
        let mut kind = 0u32;
        let mut size = 0u32;
        if RegQueryValueExW(key, name.as_ptr(), std::ptr::null(), &mut kind, std::ptr::null_mut(), &mut size) != 0
            || kind != REG_SZ
            || size == 0
        {
            return None;
        }
        let mut buffer = vec![0u8; size as usize + 2];
        if RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            buffer.as_mut_ptr(),
            &mut size,
        ) != 0
        {
            return None;
        }
        let units: Vec<u16> = buffer
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    unsafe fn read_dword(key: HKEY, name: &str) -> Option<u32> {
        let name = wide(name);
        let mut kind = 0u32;
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        if RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut kind,
            (&mut value as *mut u32).cast(),
            &mut size,
        ) != 0
            || kind != REG_DWORD
        {
            return None;
        }
        Some(value)
    }

    let root = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render");
    let name_key = "{a45c254e-df1c-4efd-8020-67d146a850e0},2";
    unsafe {
        let mut root_key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, root.as_ptr(), 0, KEY_READ, &mut root_key) != 0 {
            return (false, false);
        }
        let mut installed = false;
        let mut active = false;
        let mut index = 0u32;
        loop {
            let mut buffer = [0u16; 256];
            let mut length = buffer.len() as u32;
            if RegEnumKeyExW(
                root_key,
                index,
                buffer.as_mut_ptr(),
                &mut length,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
            {
                break;
            }
            index += 1;
            let child = String::from_utf16_lossy(&buffer[..length as usize]);
            let mut child_key: HKEY = std::ptr::null_mut();
            let child_path = wide(&child);
            if RegOpenKeyExW(root_key, child_path.as_ptr(), 0, KEY_READ, &mut child_key) != 0 {
                continue;
            }
            let state = read_dword(child_key, "DeviceState");
            let mut props_key: HKEY = std::ptr::null_mut();
            let props_path = wide("Properties");
            if RegOpenKeyExW(child_key, props_path.as_ptr(), 0, KEY_READ, &mut props_key) == 0 {
                if let Some(friendly) = read_string(props_key, name_key) {
                    if friendly.to_ascii_lowercase().contains("cable input") {
                        installed = true;
                        if state == Some(1) {
                            active = true;
                        }
                    }
                }
                RegCloseKey(props_key);
            }
            RegCloseKey(child_key);
        }
        RegCloseKey(root_key);
        (installed, active)
    }
}

pub fn cable_endpoints() -> (bool, Option<String>, Option<String>) {
    // 只报「真正的 CABLE Input」，别把回退用的默认设备当成虚拟声卡
    let render = cable_render_session_only();
    let capture = cpal::default_host()
        .input_devices()
        .ok()
        .and_then(|mut devices| {
            devices.find_map(|device| {
                let name = device.name().ok()?;
                name.to_ascii_lowercase()
                    .contains("cable output")
                    .then_some(name)
            })
        });
    (render.is_some() && capture.is_some(), render, capture)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an installed VB-CABLE render/capture pair"]
    fn virtual_cable_round_trip() {
        fn capture<T: cpal::SizedSample>(
            device: &cpal::Device,
            config: &cpal::StreamConfig,
            values: Queue,
        ) -> cpal::Stream
        where
            f32: cpal::FromSample<T>,
        {
            use cpal::Sample;
            let channels = config.channels as usize;
            device
                .build_input_stream(
                    config,
                    move |data: &[T], _| {
                        values.lock().unwrap().extend(
                            data.chunks_exact(channels)
                                .map(|frame| f32::from_sample(frame[0])),
                        );
                    },
                    |error| eprintln!("capture error: {error}"),
                    None,
                )
                .unwrap()
        }

        let device = cpal::default_host()
            .input_devices()
            .unwrap()
            .find(|device| {
                device
                    .name()
                    .is_ok_and(|name| name.to_ascii_lowercase().contains("cable output"))
            })
            .expect("missing CABLE Output");
        let format = device.default_input_config().unwrap();
        let sample_format = format.sample_format();
        let config: cpal::StreamConfig = format.into();
        let values: Queue = Arc::new(Mutex::new(VecDeque::new()));
        let stream = match sample_format {
            cpal::SampleFormat::F32 => capture::<f32>(&device, &config, values.clone()),
            cpal::SampleFormat::I16 => capture::<i16>(&device, &config, values.clone()),
            cpal::SampleFormat::U16 => capture::<u16>(&device, &config, values.clone()),
            other => panic!("unsupported capture format: {other:?}"),
        };
        stream.play().unwrap();
        let (name, health) = prepare(false).unwrap();
        let source_rate = 16000;
        let frequency = 1000.0;
        let tone = (0..source_rate / 4)
            .map(|i| {
                let phase = std::f32::consts::TAU * frequency * i as f32 / source_rate as f32;
                (phase.sin() * 8000.0) as i16
            })
            .collect();
        push(tone, source_rate).unwrap();
        std::thread::sleep(Duration::from_millis(900));
        drop(stream);
        assert!(health.load(Ordering::Relaxed));
        let mut values = values.lock().unwrap();
        let frames = values.make_contiguous();
        let rate = config.sample_rate.0 as f32;
        let window = config.sample_rate.0 as usize / 25;
        let best = frames
            .chunks_exact(window)
            .filter_map(|frames| {
                let (mut sine, mut cosine, mut energy) = (0.0, 0.0, 0.0);
                for (i, &sample) in frames.iter().enumerate() {
                    let phase = std::f32::consts::TAU * frequency * i as f32 / rate;
                    sine += sample * phase.sin();
                    cosine += sample * phase.cos();
                    energy += sample * sample;
                }
                let rms = (energy / window as f32).sqrt();
                (rms > 0.005)
                    .then(|| 2.0 * (sine * sine + cosine * cosine) / (window as f32 * energy))
            })
            .fold(0.0_f32, f32::max);
        eprintln!(
            "{name} → {} at {} Hz: 1 kHz tone energy ratio {best:.3}",
            device.name().unwrap(),
            rate
        );
        assert!(
            best > 0.75,
            "expected the 16 kHz PCM test tone at the corresponding capture frequency"
        );
    }

    #[test]
    fn converts_to_actual_endpoint_rate_without_losing_packet_boundaries() {
        let samples = [0, 3000, 6000, 9000];
        let mut split = VecDeque::new();
        let mut whole = VecDeque::new();
        let mut converter = Resampler::default();
        for packet in samples.chunks(2) {
            converter.append(packet, 16000, 48000, &mut split);
        }
        Resampler::default().append(&samples, 16000, 48000, &mut whole);
        assert_eq!(split, whole);
        assert_eq!(split.len(), 12);
        assert!((split[4] - 1000.0 / 32768.0).abs() < 0.00001);
    }
}
