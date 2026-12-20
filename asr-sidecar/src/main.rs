//! VOXLINE 离线识别 sidecar。
//!
//! 两种用法：
//! - `voxline-asr <模型目录> <wav 文件>`：一次性识别，输出一行文字。
//! - `voxline-asr --serve <模型目录>`：常驻服务，模型只加载一次，
//!   从 stdin 读帧协议，边收音频边识别，缩短松手后的上屏时间。
//!
//! 帧协议（stdin）：`[u8 类型][u32 小端长度][负载]`
//! - 1 = 音频（16k 单声道 s16le PCM）
//! - 2 = 识别当前已收到的音频（结果写一行到 stdout，不清空缓冲）
//! - 3 = 清空缓冲（新一轮语音开始）
//! - 4 = 退出

use std::io::{Read, Write};
use std::time::Instant;

const FRAME_AUDIO: u8 = 1;
const FRAME_DECODE: u8 = 2;
const FRAME_RESET: u8 = 3;
const FRAME_QUIT: u8 = 4;
const SAMPLE_RATE: i32 = 16_000;

fn build_recognizer(model_dir: &str) -> Option<sherpa_onnx::OfflineRecognizer> {
    let mut config = sherpa_onnx::OfflineRecognizerConfig::default();
    config.model_config.sense_voice = sherpa_onnx::OfflineSenseVoiceModelConfig {
        model: Some(
            std::path::Path::new(model_dir)
                .join("model.int8.onnx")
                .to_string_lossy()
                .to_string(),
        ),
        language: Some("auto".into()),
        use_itn: true,
    };
    config.model_config.tokens = Some(
        std::path::Path::new(model_dir)
            .join("tokens.txt")
            .to_string_lossy()
            .to_string(),
    );
    config.model_config.num_threads = 4;
    sherpa_onnx::OfflineRecognizer::create(&config)
}

fn decode(recognizer: &sherpa_onnx::OfflineRecognizer, samples: &[f32]) -> String {
    if samples.is_empty() {
        return String::new();
    }
    let started = Instant::now();
    let stream = recognizer.create_stream();
    stream.accept_waveform(SAMPLE_RATE, samples);
    recognizer.decode(&stream);
    let text = stream
        .get_result()
        .map(|result| result.text)
        .unwrap_or_default();
    eprintln!(
        "decode {} ms ({} samples)",
        started.elapsed().as_millis(),
        samples.len()
    );
    text.trim().to_string()
}

fn read_frame_header(input: &mut impl Read, header: &mut [u8; 5]) -> std::io::Result<bool> {
    let mut filled = 0;
    while filled < header.len() {
        match input.read(&mut header[filled..]) {
            Ok(0) => return Ok(false),
            Ok(read) => filled += read,
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

fn read_payload(input: &mut impl Read, length: usize) -> std::io::Result<Option<Vec<u8>>> {
    if length == 0 {
        return Ok(Some(Vec::new()));
    }
    let mut payload = vec![0u8; length];
    let mut filled = 0;
    while filled < length {
        match input.read(&mut payload[filled..]) {
            Ok(0) => return Ok(None),
            Ok(read) => filled += read,
            Err(error) => return Err(error),
        }
    }
    Ok(Some(payload))
}

fn serve(model_dir: &str) {
    let Some(recognizer) = build_recognizer(model_dir) else {
        eprintln!("model load failed: {model_dir}");
        std::process::exit(3);
    };
    eprintln!("serve ready");
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut samples: Vec<f32> = Vec::new();
    let mut header = [0u8; 5];
    let mut stdout = std::io::stdout();
    loop {
        match read_frame_header(&mut input, &mut header) {
            Ok(false) => break,
            Ok(true) => {}
            Err(error) => {
                eprintln!("read failed: {error}");
                break;
            }
        }
        let kind = header[0];
        let length = u32::from_le_bytes([header[1], header[2], header[3], header[4]]) as usize;
        let payload = match read_payload(&mut input, length) {
            Ok(Some(payload)) => payload,
            Ok(None) => break,
            Err(error) => {
                eprintln!("read failed: {error}");
                break;
            }
        };
        match kind {
            FRAME_AUDIO => {
                for pair in payload.chunks_exact(2) {
                    let value = i16::from_le_bytes([pair[0], pair[1]]);
                    samples.push(f32::from(value) / 32768.0);
                }
            }
            FRAME_DECODE => {
                let text = decode(&recognizer, &samples);
                let _ = writeln!(stdout, "{text}");
                let _ = stdout.flush();
            }
            FRAME_RESET => samples.clear(),
            FRAME_QUIT => break,
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--serve") {
        let model_dir = args.get(2).cloned().unwrap_or_default();
        if model_dir.is_empty() {
            eprintln!("usage: voxline-asr --serve <model_dir>");
            std::process::exit(2);
        }
        serve(&model_dir);
        return;
    }

    let model_dir = match args.get(1) {
        Some(value) => value.clone(),
        None => {
            eprintln!("usage: voxline-asr <model_dir> <wav>");
            std::process::exit(2);
        }
    };
    let wav_path = match args.get(2) {
        Some(value) => value.clone(),
        None => {
            eprintln!("usage: voxline-asr <model_dir> <wav>");
            std::process::exit(2);
        }
    };

    let Some(recognizer) = build_recognizer(&model_dir) else {
        eprintln!("model load failed: {model_dir}");
        std::process::exit(3);
    };

    let Some(wave) = sherpa_onnx::Wave::read(&wav_path) else {
        eprintln!("wav read failed: {wav_path}");
        std::process::exit(4);
    };
    let started = Instant::now();
    let stream = recognizer.create_stream();
    stream.accept_waveform(wave.sample_rate(), wave.samples());
    recognizer.decode(&stream);
    let text = stream
        .get_result()
        .map(|result| result.text)
        .unwrap_or_default();
    eprintln!("decode {} ms", started.elapsed().as_millis());
    println!("{}", text.trim());
}
