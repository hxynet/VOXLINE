//! 设备档案里的输入参数：这只遥控器在 Windows 里是什么栈、报告长什么样。

use serde_json::{json, Value};

/// 未填写档案时的默认值，等于小米 RC003 现有行为。
const DEFAULT_VID: &str = "012717";
const DEFAULT_PID: &str = "32b8";
const DEFAULT_REV: &str = "00a4";
const DEFAULT_SERVICE: &str = "00001812-0000-1000-8000-00805f9b34fb";
const DEFAULT_VOICE_USAGE: u16 = 0x003e;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    HidGatt,
    /// 按键是短 HID 报告，只能直接读集合。
    HidDirect,
    Atvv,
    Unsupported,
}

impl Kind {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "hid_gatt" => Some(Self::HidGatt),
            "hid_direct" => Some(Self::HidDirect),
            "atvv" => Some(Self::Atvv),
            "unsupported" => Some(Self::Unsupported),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::HidGatt => "hid_gatt",
            Self::HidDirect => "hid_direct",
            Self::Atvv => "atvv",
            Self::Unsupported => "unsupported",
        }
    }
}

/// 语音键的用法：按住说话，或者按一下开始、再按一下停止。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VoiceMode {
    #[default]
    Hold,
    Toggle,
    /// 两种都支持：短按开始、再按停止；按住则松手即停。
    Both,
}

/// 语音键的触发来源：走 ATVV 控制通道，还是走报告里的 usage 过滤。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceTrigger {
    Usage,
    Atvv,
}

impl VoiceTrigger {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "usage" => Some(Self::Usage),
            "atvv" => Some(Self::Atvv),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Usage => "usage",
            Self::Atvv => "atvv",
        }
    }
}

impl VoiceMode {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "hold" => Some(Self::Hold),
            "toggle" | "click" => Some(Self::Toggle),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Toggle => "toggle",
            Self::Both => "both",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub length: usize,
    pub prefix: String,
    pub offset: usize,
    pub width: usize,
    pub slots: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    pub kind: Kind,
    pub address: String,
    pub vid: String,
    pub pid: String,
    pub rev: String,
    pub service: String,
    pub report: Report,
    pub voice_usage: u16,
    pub voice_mode: VoiceMode,
    /// 是否让 tap 只转 usage（设备自己进不了 Windows 输入层时用）。
    pub watch_usages: bool,
    /// 语音键从哪里来：ATVV 控制通道，还是报告里的 usage。
    pub voice_trigger: VoiceTrigger,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            kind: Kind::HidGatt,
            address: String::new(),
            vid: DEFAULT_VID.into(),
            pid: DEFAULT_PID.into(),
            rev: DEFAULT_REV.into(),
            service: DEFAULT_SERVICE.into(),
            report: Report {
                length: 9,
                prefix: "010000".into(),
                offset: 3,
                width: 2,
                slots: 3,
            },
            voice_usage: DEFAULT_VOICE_USAGE,
            voice_mode: VoiceMode::Hold,
            watch_usages: false,
            voice_trigger: VoiceTrigger::Usage,
        }
    }
}

fn hex_field(value: &Value, name: &str) -> Result<String, String> {
    let text = value.get(name).unwrap_or(&Value::Null);
    if text.is_null() {
        return Err(format!("缺少 {name}"));
    }
    let text = text
        .as_str()
        .ok_or_else(|| format!("{name} 必须是字符串"))?
        .trim()
        .to_ascii_lowercase();
    // Windows 的 VID 通常是 4 位，但硬件 ID 里也有 6 位写法，按 2..=8 位接受。
    if !(2..=8).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{name} 必须是 2..8 位十六进制"));
    }
    Ok(text)
}

fn number(value: &Value, name: &str, low: usize, high: usize) -> Result<usize, String> {
    let raw = value.get(name).ok_or_else(|| format!("缺少 {name}"))?;
    let number = raw.as_u64().ok_or_else(|| format!("{name} 必须是整数"))?;
    let number = usize::try_from(number).map_err(|_| format!("{name} 超出范围"))?;
    if number < low || number > high {
        return Err(format!("{name} 必须在 {low}..{high} 之间"));
    }
    Ok(number)
}

impl Input {
    /// 未建档的遥控器：按 ATVV 触发，不猜测它的 HID 布局。
    /// 是否需要常驻报告 tap：只看档案有没有声明报告布局，不区分厂商。
    pub fn taps_reports(&self) -> bool {
        self.report.length >= 2 && !self.report.prefix.is_empty() && !self.address.is_empty()
    }

    pub fn atvv_only() -> Self {
        Self {
            kind: Kind::Atvv,
            ..Self::default()
        }
    }

    /// 从设备记录的 `input` 字段解析；完全没有就返回默认档案。
    pub fn from_device(device: &Value) -> Result<Self, String> {
        match device.get("input") {
            None | Some(Value::Null) => Ok(Self::default()),
            Some(value) if value.as_object().is_some_and(|object| object.is_empty()) => {
                Ok(Self::default())
            }
            Some(value) => Self::parse(value),
        }
    }

    pub fn parse(value: &Value) -> Result<Self, String> {
        let kind_text = value
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| "缺少 kind".to_string())?;
        let kind = Kind::parse(kind_text)
            .ok_or_else(|| "kind 只能是 hid_gatt / atvv / unsupported".to_string())?;
        let mut input = Self {
            kind,
            ..Self::default()
        };

        if let Some(address) = value.get("address") {
            if !address.is_null() {
                let text = address
                    .as_str()
                    .ok_or_else(|| "address 必须是字符串".to_string())?
                    .trim()
                    .to_ascii_lowercase();
                if !text.is_empty()
                    && (text.len() != 12 || !text.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err("address 必须是 12 位十六进制蓝牙地址".into());
                }
                input.address = text;
            }
        }
        if let Some(flag) = value.get("watch_usages").and_then(Value::as_bool) {
            input.watch_usages = flag;
        }
        if let Some(trigger) = value.get("voice_trigger").and_then(Value::as_str) {
            input.voice_trigger = VoiceTrigger::parse(trigger)
                .ok_or_else(|| "voice_trigger 只能是 usage / atvv".to_string())?;
        } else if kind == Kind::Atvv {
            // 纯 ATVV 设备的语音键由遥控器自己发起控制报文。
            input.voice_trigger = VoiceTrigger::Atvv;
        }
        if let Some(mode) = value.get("voice_mode").filter(|value| !value.is_null()) {
            let text = mode
                .as_str()
                .ok_or_else(|| "voice_mode 必须是字符串".to_string())?;
            input.voice_mode = VoiceMode::parse(text)
                .ok_or_else(|| "voice_mode 只能是 hold / toggle".to_string())?;
        }
        // 只有「不支持」才不需要硬件/报告信息；hid_direct 同样要按 VID/PID 找设备。
        if kind == Kind::Unsupported {
            return Ok(input);
        }

        if let Some(hardware) = value.get("hardware").filter(|value| !value.is_null()) {
            input.vid = hex_field(hardware, "vid")?;
            input.pid = hex_field(hardware, "pid")?;
            input.rev = hex_field(hardware, "rev")?;
        }
        if let Some(service) = value.get("service").filter(|value| !value.is_null()) {
            let text = service
                .as_str()
                .ok_or_else(|| "service 必须是字符串".to_string())?;
            let text = text
                .trim()
                .trim_matches(|c| c == '{' || c == '}')
                .to_ascii_lowercase();
            let groups: Vec<&str> = text.split('-').collect();
            let shape = [8, 4, 4, 4, 12];
            if groups.len() != 5
                || groups.iter().zip(shape).any(|(group, size)| {
                    group.len() != size || !group.bytes().all(|b| b.is_ascii_hexdigit())
                })
            {
                return Err("service 必须是 GUID".into());
            }
            input.service = text;
        }
        if let Some(report) = value.get("report").filter(|value| !value.is_null()) {
            let length = number(report, "length", 2, 64)?;
            let prefix = report
                .get("prefix")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if prefix.len() % 2 != 0
                || !prefix.bytes().all(|b| b.is_ascii_hexdigit())
                || prefix.len() / 2 >= length
            {
                return Err("report.prefix 必须是不超过报告长度的整字节十六进制".into());
            }
            let offset = number(report, "offset", prefix.len() / 2, length - 1)?;
            let width = number(report, "width", 1, 2)?;
            let slots = number(report, "slots", 1, 16)?;
            if offset + width * slots > length {
                return Err("report 槽位超出报告长度".into());
            }
            input.report = Report {
                length,
                prefix,
                offset,
                width,
                slots,
            };
        }
        if let Some(usage) = value.get("voice_usage").filter(|value| !value.is_null()) {
            let usage = usage
                .as_u64()
                .ok_or_else(|| "voice_usage 必须是整数".to_string())?;
            // 0 表示「这台设备还没录到语音键 usage」（ATVV 设备就是 0），不是非法值。
            if usage > 0xffff {
                return Err("voice_usage 必须在 0..65535 之间".into());
            }
            input.voice_usage = usage as u16;
        }
        Ok(input)
    }

    pub fn hardware_token(&self) -> String {
        format!("_dev_vid&{}_pid&{}_rev&{}", self.vid, self.pid, self.rev)
    }

    /// 交给助手的档案；字段名和前端一致。
    pub fn to_json(&self) -> Value {
        json!({
            "kind": self.kind.as_str(),
            "address": self.address,
            "hardware": { "vid": self.vid, "pid": self.pid, "rev": self.rev },
            "service": self.service,
            "report": {
                "length": self.report.length,
                "prefix": self.report.prefix,
                "offset": self.report.offset,
                "width": self.report.width,
                "slots": self.report.slots,
            },
            "voice_usage": self.voice_usage,
            "voice_mode": self.voice_mode.as_str(),
            "watch_usages": self.watch_usages,
            "voice_trigger": self.voice_trigger.as_str(),
        })
    }
}

/// 从设备热点里找出语音键，并读取它是否支持「单击开始」。
/// 没有显式标注时，沿用旧数据的约定：id/key 为 mic 的那个就是语音键。
pub fn voice_mode_from_hotspots(device: &Value) -> Option<VoiceMode> {
    let buttons = device.get("buttons")?.as_array()?;
    let voice = buttons
        .iter()
        .find(|button| button.get("role").and_then(Value::as_str) == Some("voice"))
        .or_else(|| {
            // 显式标成「普通键」的热点不再按 id 猜成语音键。
            buttons.iter().find(|button| {
                button.get("role").is_none()
                    && ["id", "key"].iter().any(|field| {
                        button
                            .get(*field)
                            .and_then(Value::as_str)
                            .is_some_and(|value| value == "mic")
                    })
            })
        })?;
    if let Some(mode) = voice
        .get("voiceMode")
        .and_then(Value::as_str)
        .and_then(VoiceMode::parse)
    {
        return Some(mode);
    }
    Some(
        if voice.get("voiceClick").and_then(Value::as_bool) == Some(true) {
            VoiceMode::Toggle
        } else {
            VoiceMode::Hold
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(input: Value) -> Value {
        json!({ "id": "custom-1", "name": "遥控器", "input": input })
    }

    #[test]
    fn missing_profile_keeps_the_rc003_defaults() {
        let input = Input::from_device(&json!({"id": "x"})).unwrap();
        assert_eq!(input, Input::default());
        assert_eq!(input.hardware_token(), "_dev_vid&012717_pid&32b8_rev&00a4");
        assert_eq!(input.report.length, 9);
        assert_eq!(input.voice_usage, 0x003e);
    }

    #[test]
    fn a_standard_keyboard_layout_is_accepted() {
        let input = Input::from_device(&device(json!({
            "kind": "hid_gatt",
            "address": "C05D39FA1A78",
            "hardware": { "vid": "1234", "pid": "ABCD", "rev": "0100" },
            "service": "{00001812-0000-1000-8000-00805F9B34FB}",
            "report": { "length": 8, "prefix": "", "offset": 2, "width": 1, "slots": 6 },
            "voice_usage": 102
        })))
        .unwrap();
        assert_eq!(input.address, "c05d39fa1a78");
        assert_eq!(input.hardware_token(), "_dev_vid&1234_pid&abcd_rev&0100");
        assert_eq!(input.service, "00001812-0000-1000-8000-00805f9b34fb");
        assert_eq!(input.report.offset, 2);
        assert_eq!(input.report.width, 1);
        assert_eq!(input.voice_usage, 0x66);
    }

    #[test]
    fn invalid_profiles_are_rejected_rather_than_clamped() {
        for bad in [
            json!({ "kind": "usb" }),
            json!({ "kind": "hid_gatt", "address": "c05d39fa1a7" }),
            json!({ "kind": "hid_gatt", "hardware": { "vid": "0127zz", "pid": "32b8", "rev": "00a4" } }),
            json!({ "kind": "hid_gatt", "hardware": { "vid": "0", "pid": "32b8", "rev": "00a4" } }),
            json!({ "kind": "hid_gatt", "service": "00001812-0000-1000-8000" }),
            json!({ "kind": "hid_gatt", "report": { "length": 9, "prefix": "0100000", "offset": 6, "width": 2, "slots": 3 } }),
            json!({ "kind": "hid_gatt", "report": { "length": 9, "prefix": "010000", "offset": 8, "width": 2, "slots": 2 } }),
            json!({ "kind": "hid_gatt", "report": { "length": 9, "prefix": "010000", "offset": 4, "width": 3, "slots": 1 } }),
            json!({ "kind": "hid_gatt", "report": { "length": 9, "prefix": "010000", "offset": 3, "width": 2, "slots": 0 } }),
            json!({ "kind": "hid_gatt", "voice_usage": 70000 }),
        ] {
            assert!(
                Input::from_device(&device(bad.clone())).is_err(),
                "accepted {bad}"
            );
        }
    }

    #[test]
    fn atvv_profiles_need_no_report_layout() {
        let input = Input::from_device(&device(json!({ "kind": "atvv" }))).unwrap();
        assert_eq!(input.kind, Kind::Atvv);
        assert_eq!(input.report.length, 9);
        assert_eq!(
            Input::from_device(&device(json!({ "kind": "unsupported" })))
                .unwrap()
                .kind,
            Kind::Unsupported
        );
    }

    #[test]
    fn hotspot_marks_the_voice_key_and_its_click_behaviour() {
        let hold = json!({ "buttons": [{ "id": "mic" }] });
        assert_eq!(voice_mode_from_hotspots(&hold), Some(VoiceMode::Hold));
        let click = json!({ "buttons": [{ "id": "a" }, { "id": "mic", "voiceClick": true }] });
        assert_eq!(voice_mode_from_hotspots(&click), Some(VoiceMode::Toggle));
        let explicit = json!({ "buttons": [{ "id": "x", "role": "voice", "voiceClick": true }] });
        assert_eq!(voice_mode_from_hotspots(&explicit), Some(VoiceMode::Toggle));
        let normal = json!({ "buttons": [{ "id": "mic", "role": "normal", "voiceClick": true }] });
        assert_eq!(voice_mode_from_hotspots(&normal), None);
        assert_eq!(voice_mode_from_hotspots(&json!({})), None);
    }

    #[test]
    fn voice_mode_defaults_to_hold_and_accepts_toggle() {
        assert_eq!(Input::default().voice_mode, VoiceMode::Hold);
        let toggle =
            Input::from_device(&device(json!({ "kind": "atvv", "voice_mode": "toggle" }))).unwrap();
        assert_eq!(toggle.voice_mode, VoiceMode::Toggle);
        assert!(
            Input::from_device(&device(json!({ "kind": "atvv", "voice_mode": "press" }))).is_err()
        );
        assert_eq!(toggle.to_json()["voice_mode"], "toggle");
    }

    #[test]
    fn profile_round_trips_through_the_wire_format() {
        let input = Input::from_device(&device(json!({
            "kind": "hid_gatt",
            "hardware": { "vid": "012717", "pid": "32b8", "rev": "00a4" },
            "report": { "length": 9, "prefix": "010000", "offset": 3, "width": 2, "slots": 3 },
            "voice_usage": 62
        })))
        .unwrap();
        assert_eq!(Input::parse(&input.to_json()).unwrap(), input);
    }
}
