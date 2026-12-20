//! 用系统麦克风做本地识别：按下开始采集，松开把这段音频交给本地模型转文字。
//!
//! 与 `system_mic` 的区别：那边把声音写进虚拟声卡交给输入法；
//! 这里直接把 16k 单声道样本喂给 `asr` 的识别会话，识别结果直接输入到前台窗口。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::Sample as _;

static STOP: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// 采集线程在跑，但还没收到第一批样本时也要能正确收尾。
static STARTED_RATE: Mutex<u32> = Mutex::new(0);

pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

/// 开始录音 + 本地识别。`device` 为空时用系统默认麦克风。
pub fn start(device: Option<String>) -> Result<(), String> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    crate::asr::capture_start_forced();
    crate::overlay::set_visible(true);
    let flag = Arc::new(AtomicBool::new(false));
    let thread_flag = flag.clone();
    let result = std::thread::Builder::new()
        .name("voxline-asr-mic".into())
        .spawn(move || run(device, thread_flag));
    match result {
        Ok(_) => {
            *STOP.lock().unwrap() = Some(flag);
            *STARTED_RATE.lock().unwrap() = 0;
            Ok(())
        }
        Err(error) => {
            RUNNING.store(false, Ordering::SeqCst);
            crate::overlay::set_visible(false);
            Err(format!("启动麦克风线程失败：{error}"))
        }
    }
}

/// 停止录音并结算识别结果。
pub fn stop() {
    let taken = STOP.lock().unwrap().take();
    if let Some(flag) = taken {
        flag.store(true, Ordering::SeqCst);
    }
    if !RUNNING.swap(false, Ordering::SeqCst) {
        return;
    }
    crate::overlay::set_visible(false);
    let rate = {
        let guard = STARTED_RATE.lock().unwrap();
        if *guard == 0 { 16000 } else { *guard }
    };
    crate::asr::capture_finish_forced(rate);
}

fn run(device_name: Option<String>, flag: Arc<AtomicBool>) {
    let host = cpal::default_host();
    let wanted = device_name.unwrap_or_default();
    let device = if wanted.trim().is_empty() {
        match host.default_input_device() {
            Some(device) => device,
            None => {
                eprintln!("[voxline] asr mic: no default input");
                RUNNING.store(false, Ordering::SeqCst);
                return;
            }
        }
    } else {
        match host
            .input_devices()
            .ok()
            .and_then(|mut items| items.find(|item| item.name().ok().as_deref() == Some(wanted.as_str())))
        {
            Some(device) => device,
            None => {
                eprintln!("[voxline] asr mic: device not found: {wanted}");
                RUNNING.store(false, Ordering::SeqCst);
                return;
            }
        }
    };

    let Ok(supported) = device.default_input_config() else {
        RUNNING.store(false, Ordering::SeqCst);
        return;
    };
    let channels = supported.channels().max(1) as usize;
    let rate = supported.sample_rate().0;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();

    let stream = match format {
        cpal::SampleFormat::F32 => build::<f32>(&device, &config, channels, rate),
        cpal::SampleFormat::I16 => build::<i16>(&device, &config, channels, rate),
        cpal::SampleFormat::U16 => build::<u16>(&device, &config, channels, rate),
        other => {
            eprintln!("[voxline] asr mic: unsupported format {other:?}");
            RUNNING.store(false, Ordering::SeqCst);
            return;
        }
    };

    let Ok(stream) = stream else {
        RUNNING.store(false, Ordering::SeqCst);
        return;
    };
    if stream.play().is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        return;
    }
    eprintln!("[voxline] asr mic started: {rate} Hz, {channels} ch");
    while !flag.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(30));
    }
    drop(stream);
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    rate: u32,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample + cpal::Sample,
    f32: cpal::FromSample<T>,
{
    *STARTED_RATE.lock().unwrap() = 16000;
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mut mono = Vec::with_capacity(data.len() / channels);
            for frame in data.chunks(channels) {
                let value: f32 = f32::from_sample(frame[0]);
                mono.push((value.clamp(-1.0, 1.0) * 32767.0) as i16);
            }
            let samples = resample_16k(&mono, rate);
            if !samples.is_empty() {
                crate::asr::capture_append(&samples, 16000);
            }
        },
        move |error| eprintln!("[voxline] asr mic stream error: {error}"),
        None,
    )
}

/// 线性重采样到 16k，识别端只接受 16k 单声道。
pub(crate) fn resample_16k(samples: &[i16], rate: u32) -> Vec<i16> {
    if rate == 16000 || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = rate as f64 / 16000.0;
    let out_len = ((samples.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let position = index as f64 * ratio;
        let left = position.floor() as usize;
        let right = (left + 1).min(samples.len() - 1);
        let weight = position - left as f64;
        let value = samples[left] as f64 * (1.0 - weight) + samples[right] as f64 * weight;
        out.push(value as i16);
    }
    out
}
