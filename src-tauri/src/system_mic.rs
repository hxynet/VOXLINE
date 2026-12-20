//! 系统拾音：没有语音键的遥控器，可以把一个普通键绑成「启动系统拾音」。
//!
//! 按下开始用电脑麦克风采集，松开停止；音频走和遥控器语音相同的虚拟声卡链路，
//! 输入法那边看到的是同一个麦克风。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::Sample as _;

/// 采集线程的停止开关；`Stream` 不是 Send，只能在它自己创建的那个线程里活着。
static STOP: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// 可用的录音设备名（供设置页下拉）。
pub fn input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut names: Vec<String> = devices.filter_map(|device| device.name().ok()).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

/// 开始拾音；`device_name` 为空时用系统默认麦克风。
pub fn start(device_name: Option<String>) -> Result<String, String> {
    stop();
    let (tx, rx) = mpsc::channel::<Result<String, String>>();
    let flag = Arc::new(AtomicBool::new(false));
    let thread_flag = flag.clone();
    std::thread::Builder::new()
        .name("voxline-system-mic".into())
        .spawn(move || run(device_name, thread_flag, tx))
        .map_err(|error| format!("启动麦克风线程失败：{error}"))?;

    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(Ok(name)) => {
            *STOP.lock().unwrap() = Some(flag);
            RUNNING.store(true, Ordering::Relaxed);
            Ok(name)
        }
        Ok(Err(error)) => Err(error),
        Err(_) => Err("启动麦克风超时".into()),
    }
}

pub fn stop() {
    let taken = STOP.lock().unwrap().take();
    if let Some(flag) = taken {
        flag.store(true, Ordering::Relaxed);
        eprintln!("[voxline] system mic stopped");
    }
    RUNNING.store(false, Ordering::Relaxed);
}

fn run(
    device_name: Option<String>,
    flag: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<String, String>>,
) {
    let started = (|| -> Result<(cpal::Stream, String, u32, usize), String> {
        let host = cpal::default_host();
        let wanted = device_name.unwrap_or_default();
        let device = if wanted.trim().is_empty() {
            host.default_input_device()
                .ok_or_else(|| "没有可用的默认麦克风".to_string())?
        } else {
            host.input_devices()
                .map_err(|error| error.to_string())?
                .find(|device| device.name().map(|name| name == wanted).unwrap_or(false))
                .ok_or_else(|| format!("找不到麦克风：{wanted}"))?
        };
        let supported = device
            .default_input_config()
            .map_err(|error| format!("读取麦克风格式失败：{error}"))?;
        let channels = supported.channels() as usize;
        let rate = supported.sample_rate().0;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let name = device.name().unwrap_or_else(|_| "系统麦克风".to_string());
        let stream = match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, &config, channels, rate),
            cpal::SampleFormat::I16 => build::<i16>(&device, &config, channels, rate),
            cpal::SampleFormat::U16 => build::<u16>(&device, &config, channels, rate),
            other => return Err(format!("不支持的麦克风格式：{other:?}")),
        }
        .map_err(|error| format!("打开麦克风失败：{error}"))?;
        stream
            .play()
            .map_err(|error| format!("启动麦克风失败：{error}"))?;
        Ok((stream, name, rate, channels))
    })();

    match started {
        Ok((stream, name, rate, channels)) => {
            eprintln!("[voxline] system mic started: {name}, {rate} Hz, {channels} channels");
            let _ = ready.send(Ok(name));
            // 一直持有 stream，直到松手置位；退出时 drop 即关闭。
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(40));
            }
            drop(stream);
        }
        Err(error) => {
            let _ = ready.send(Err(error));
        }
    }
}

fn build<T>(device: &cpal::Device, config: &cpal::StreamConfig, channels: usize, rate: u32)
-> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample + cpal::Sample,
    f32: cpal::FromSample<T>,
{
    let channels = channels.max(1);
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mut samples = Vec::with_capacity(data.len() / channels);
            for frame in data.chunks(channels) {
                // 多声道直接取第一路：拾音只要人声，混音没有意义。
                let value: f32 = f32::from_sample(frame[0]);
                samples.push((value.clamp(-1.0, 1.0) * 32767.0) as i16);
            }
            if !samples.is_empty() {
                // 音源只负责发布；写虚拟声卡还是喂识别，由处理模块自己决定。
                crate::audio_bus::publish(&samples, rate);
            }
        },
        move |error| eprintln!("[voxline] system mic stream error: {error}"),
        None,
    )
}
