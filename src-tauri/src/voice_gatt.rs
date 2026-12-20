//! WinRT GATT 客户端：按设备 Id 连接已配对设备（仿 VOXLINE 的做法）。
//!
//! 要点：
//! - 用 `BluetoothLEDevice.GetDeviceSelectorFromPairingState(true)` 列已配对设备；
//! - 用 `BluetoothLEDevice.FromIdAsync(id)` 连接（不是扫描）；
//! - 服务和特征都用 **Uncached** 读，避免 Windows 的 GATT 缓存缺项。
//!
//! WinRT 对象不是 Send，所以整条链路跑在一个专用线程里，外部只发命令、收事件。

use std::sync::mpsc::{Receiver, Sender};
use std::sync::OnceLock;
use std::thread;

use windows::core::{GUID, HSTRING};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue,
    GattCommunicationStatus, GattDeviceService, GattSession, GattValueChangedEventArgs,
};
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothLEDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Foundation::TypedEventHandler;
use windows::Storage::Streams::{DataReader, DataWriter};

const ATVV_SERVICE: GUID = GUID::from_u128(0xab5e0001_5a21_4f05_bc7d_af01f617b664);
const ATVV_TX: GUID = GUID::from_u128(0xab5e0002_5a21_4f05_bc7d_af01f617b664);
const ATVV_AUDIO: GUID = GUID::from_u128(0xab5e0003_5a21_4f05_bc7d_af01f617b664);
const ATVV_CTL: GUID = GUID::from_u128(0xab5e0004_5a21_4f05_bc7d_af01f617b664);

pub enum GattCommand {
    ListPaired(Sender<Result<Vec<PairedDevice>, String>>),
    Connect {
        device_id: String,
        events: Sender<GattEvent>,
        reply: Sender<Result<Option<u64>, String>>,
    },
    Write(Vec<u8>, Sender<Result<(), String>>),
    MicOpen(Vec<u8>, u64, Sender<GattEvent>),
    MicClose(Vec<u8>),
    Disconnect,
}

pub enum GattEvent {
    Notify { audio: bool, data: Vec<u8> },
    PhysicalMic(bool),
    TapFilter(crate::tap::FilterEvent),
    ManualOpen,
    ManualClose,
    MicOpenFailed(u64, String),
    Extend,
    Shutdown,
    Disconnected,
}

#[derive(Clone, serde::Serialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
}

struct Link {
    device: BluetoothLEDevice,
    service: GattDeviceService,
    tx: GattCharacteristic,
    audio: GattCharacteristic,
    ctl: GattCharacteristic,
    audio_token: i64,
    ctl_token: i64,
    connection_token: i64,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self
            .device
            .RemoveConnectionStatusChanged(self.connection_token);
        let _ = self.audio.RemoveValueChanged(self.audio_token);
        let _ = self.ctl.RemoveValueChanged(self.ctl_token);
        let _ = self.service.Close();
        let _ = self.device.Close();
    }
}

static COMMANDS: OnceLock<Sender<GattCommand>> = OnceLock::new();

pub fn send(command: GattCommand) -> Result<(), String> {
    COMMANDS
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            thread::spawn(move || worker(rx));
            tx
        })
        .send(command)
        .map_err(|error| error.to_string())
}

pub fn write(bytes: Vec<u8>) -> Result<(), String> {
    let (reply, result) = std::sync::mpsc::channel();
    send(GattCommand::Write(bytes, reply))?;
    result
        .recv_timeout(std::time::Duration::from_secs(3))
        .map_err(|error| format!("等待 ATVV 写入结果失败：{error}"))?
}

fn worker(commands: Receiver<GattCommand>) {
    unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut link: Option<Link> = None;
    while let Ok(command) = commands.recv() {
        match command {
            GattCommand::ListPaired(reply) => {
                let _ = reply.send(list_paired_devices());
            }
            GattCommand::Connect {
                device_id,
                events,
                reply,
            } => {
                drop(link.take());
                match connect(&device_id, events) {
                    Ok(created) => {
                        if reply
                            .send(Ok(created.device.BluetoothAddress().ok()))
                            .is_ok()
                        {
                            link = Some(created);
                        }
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            GattCommand::Write(bytes, reply) => {
                let _ = reply.send(write_on_link(link.as_ref(), &bytes));
            }
            GattCommand::MicOpen(bytes, attempt, events) => {
                if let Err(error) = write_on_link(link.as_ref(), &bytes) {
                    let _ = events.send(GattEvent::MicOpenFailed(attempt, error));
                }
            }
            GattCommand::MicClose(bytes) => {
                if let Err(error) = write_on_link(link.as_ref(), &bytes) {
                    eprintln!("[voxline] ATVV mic close failed: {error}");
                }
            }
            GattCommand::Disconnect => drop(link.take()),
        }
    }
}

fn list_paired_devices() -> Result<Vec<PairedDevice>, String> {
    let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)
        .map_err(|error| error.message().to_string())?;
    let found = DeviceInformation::FindAllAsyncAqsFilter(&selector)
        .map_err(|error| error.message().to_string())?
        .get()
        .map_err(|error| error.message().to_string())?;
    let mut devices = Vec::new();
    let size = found.Size().unwrap_or(0);
    for index in 0..size {
        let Ok(info) = found.GetAt(index) else {
            continue;
        };
        let name = info
            .Name()
            .map(|value| value.to_string())
            .unwrap_or_default();
        let id = info.Id().map(|value| value.to_string()).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        devices.push(PairedDevice { id, name });
    }
    Ok(devices)
}

fn connect(device_id: &str, events: Sender<GattEvent>) -> Result<Link, String> {
    let device = BluetoothLEDevice::FromIdAsync(&HSTRING::from(device_id))
        .map_err(|error| error.message().to_string())?
        .get()
        .map_err(|error| format!("打开设备失败：{}", error.message()))?;

    // 保持连接：没有 GattSession 时，很多设备只返回服务表、特征表是空的。
    let session_id = device.BluetoothDeviceId();
    if let Ok(session) = session_id
        .map_err(|error| error.message().to_string())
        .and_then(|id| {
            GattSession::FromDeviceIdAsync(&id).map_err(|error| error.message().to_string())
        })
        .and_then(|operation| operation.get().map_err(|error| error.message().to_string()))
    {
        let _ = session.SetMaintainConnection(true);
        if let Ok(status) = session.SessionStatus() {
            eprintln!("[voxline] gatt session: {status:?}");
        }
    }

    // Windows 会缓存每个设备的 GATT 表，缓存缺项时读不到 ATVV 特征，所以要 Uncached。
    let services = device
        .GetGattServicesForUuidWithCacheModeAsync(ATVV_SERVICE, BluetoothCacheMode::Uncached)
        .map_err(|error| error.message().to_string())?
        .get()
        .map_err(|error| format!("读取 ATVV 服务失败：{}", error.message()))?;
    let list = services
        .Services()
        .map_err(|error| error.message().to_string())?;
    if list.Size().unwrap_or(0) == 0 {
        return Err("这台设备没有 ATVV 语音服务".into());
    }
    let service = list
        .GetAt(0)
        .map_err(|_| "读取 ATVV 服务失败".to_string())?;

    let characteristics = service
        .GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(|error| error.message().to_string())?
        .get()
        .map_err(|error| format!("读取特征失败：{}", error.message()))?;
    if let Ok(status) = characteristics.Status() {
        eprintln!("[voxline] characteristics status: {status:?}");
    }
    let mut list = characteristics
        .Characteristics()
        .map_err(|error| error.message().to_string())?;
    if list.Size().unwrap_or(0) == 0 {
        // 有的栈上 Uncached 反而空，退回缓存读一次。
        if let Ok(operation) = service.GetCharacteristicsAsync() {
            if let Ok(cached) = operation.get() {
                if let Ok(chars) = cached.Characteristics() {
                    if chars.Size().unwrap_or(0) > 0 {
                        list = chars;
                    }
                }
            }
        }
    }
    eprintln!(
        "[voxline] ATVV characteristics: {:?}",
        list.Size().unwrap_or(0)
    );
    for index in 0..list.Size().unwrap_or(0) {
        if let Ok(characteristic) = list.GetAt(index) {
            if let Ok(uuid) = characteristic.Uuid() {
                eprintln!("[voxline] char {uuid:?}");
            }
        }
    }
    let mut tx: Option<GattCharacteristic> = None;
    let mut audio: Option<GattCharacteristic> = None;
    let mut ctl: Option<GattCharacteristic> = None;
    for index in 0..list.Size().unwrap_or(0) {
        let Ok(characteristic) = list.GetAt(index) else {
            continue;
        };
        let Ok(uuid) = characteristic.Uuid() else {
            continue;
        };
        if uuid == ATVV_TX {
            tx = Some(characteristic);
        } else if uuid == ATVV_AUDIO {
            audio = Some(characteristic);
        } else if uuid == ATVV_CTL {
            ctl = Some(characteristic);
        }
    }
    let tx = tx.ok_or("缺少 ATVV 发送特征")?;
    let audio = audio.ok_or("缺少 ATVV 音频特征")?;
    let ctl = ctl.ok_or("缺少 ATVV 控制特征")?;
    let audio_token = subscribe(&audio, true, events.clone())?;
    let ctl_token = subscribe(&ctl, false, events.clone()).inspect_err(|_| {
        let _ = audio.RemoveValueChanged(audio_token);
    })?;
    let connection_token = device
        .ConnectionStatusChanged(&TypedEventHandler::<
            BluetoothLEDevice,
            windows::core::IInspectable,
        >::new(move |sender, _| {
            use windows::Devices::Bluetooth::BluetoothConnectionStatus;
            if sender.as_ref().and_then(|d| d.ConnectionStatus().ok())
                == Some(BluetoothConnectionStatus::Disconnected)
            {
                let _ = events.send(GattEvent::Disconnected);
            }
            Ok(())
        }))
        .map_err(|error| error.message().to_string())
        .inspect_err(|_| {
            let _ = audio.RemoveValueChanged(audio_token);
            let _ = ctl.RemoveValueChanged(ctl_token);
        })?;
    Ok(Link {
        device,
        service,
        tx,
        audio,
        ctl,
        audio_token,
        ctl_token,
        connection_token,
    })
}

fn subscribe(
    characteristic: &GattCharacteristic,
    is_audio: bool,
    events: Sender<GattEvent>,
) -> Result<i64, String> {
    let token = characteristic
        .ValueChanged(&TypedEventHandler::<
            GattCharacteristic,
            GattValueChangedEventArgs,
        >::new(move |_sender, args| {
            if let Some(args) = args.as_ref() {
                if let Ok(buffer) = args.CharacteristicValue() {
                    if let Ok(reader) = DataReader::FromBuffer(&buffer) {
                        let length = buffer.Length().unwrap_or(0) as usize;
                        let mut bytes = vec![0u8; length];
                        if reader.ReadBytes(&mut bytes).is_ok() {
                            if !is_audio {
                                match bytes.as_slice() {
                                    [0x04, reason, codec, stream, ..] => crate::voice_diagnostics::voice_trace!(watch "atvv_audio_start", serde_json::json!({"stream": stream, "reason": reason, "codec": codec})),
                                    [0x00, reason @ ..] => crate::voice_diagnostics::voice_trace!(watch "atvv_audio_stop", serde_json::json!({"reason": reason.first()})),
                                    [0x08, ..] => crate::voice_diagnostics::voice_trace!(watch "atvv_mic_button", serde_json::Value::Null),
                                    _ => {}
                                }
                            }
                            let _ = events.send(GattEvent::Notify {
                                audio: is_audio,
                                data: bytes,
                            });
                        }
                    }
                }
            }
            Ok(())
        }))
        .map_err(|error| error.message().to_string())?;
    let result = characteristic
        .WriteClientCharacteristicConfigurationDescriptorAsync(
            GattClientCharacteristicConfigurationDescriptorValue::Notify,
        )
        .and_then(|operation| operation.get())
        .map_err(|error| format!("订阅通知失败：{}", error.message()))
        .and_then(|status| require_success(status, "订阅通知"));
    if result.is_err() {
        let _ = characteristic.RemoveValueChanged(token);
    }
    result.map(|_| token)
}

fn write_on_link(link: Option<&Link>, bytes: &[u8]) -> Result<(), String> {
    let link = link.ok_or("语音通道未连接")?;
    write_value(link, bytes)
}

fn write_value(link: &Link, bytes: &[u8]) -> Result<(), String> {
    let writer = DataWriter::new().map_err(|error| error.message().to_string())?;
    writer
        .WriteBytes(bytes)
        .map_err(|error| error.message().to_string())?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|error| error.message().to_string())?;
    let result = link
        .tx
        .WriteValueWithResultAsync(&buffer)
        .and_then(|operation| operation.get())
        .map_err(|error| format!("写入失败：{}", error.message()))?;
    require_success(
        result
            .Status()
            .map_err(|error| error.message().to_string())?,
        "写入 ATVV",
    )
}

fn require_success(status: GattCommunicationStatus, action: &str) -> Result<(), String> {
    if status == GattCommunicationStatus::Success {
        Ok(())
    } else {
        Err(format!("{action}失败：{status:?}"))
    }
}
