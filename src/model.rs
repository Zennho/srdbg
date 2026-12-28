//! 核心数据模型、配置持久化及 HEX/ASCII 编解码工具。

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serialport::{DataBits, FlowControl, Parity, StopBits};
use std::fs;
use std::path::PathBuf;

/// 常见波特率预设列表。
pub const COMMON_BAUD_RATES: &[u32] = &[
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 1000000, 2000000,
];

/// 数据位选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DataBitsOption {
    Five,
    Six,
    Seven,
    Eight,
}

impl DataBitsOption {
    pub const ALL: [Self; 4] = [Self::Five, Self::Six, Self::Seven, Self::Eight];

    pub fn label(self) -> &'static str {
        match self {
            Self::Five => "5",
            Self::Six => "6",
            Self::Seven => "7",
            Self::Eight => "8",
        }
    }

    pub fn to_serialport(self) -> DataBits {
        match self {
            Self::Five => DataBits::Five,
            Self::Six => DataBits::Six,
            Self::Seven => DataBits::Seven,
            Self::Eight => DataBits::Eight,
        }
    }
}

/// 停止位选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopBitsOption {
    One,
    Two,
}

impl StopBitsOption {
    pub const ALL: [Self; 2] = [Self::One, Self::Two];

    pub fn label(self) -> &'static str {
        match self {
            Self::One => "1",
            Self::Two => "2",
        }
    }

    pub fn to_serialport(self) -> StopBits {
        match self {
            Self::One => StopBits::One,
            Self::Two => StopBits::Two,
        }
    }
}

/// 校验位选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParityOption {
    None,
    Odd,
    Even,
}

impl ParityOption {
    pub const ALL: [Self; 3] = [Self::None, Self::Odd, Self::Even];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无 (None)",
            Self::Odd => "奇校验 (Odd)",
            Self::Even => "偶校验 (Even)",
        }
    }

    pub fn to_serialport(self) -> Parity {
        match self {
            Self::None => Parity::None,
            Self::Odd => Parity::Odd,
            Self::Even => Parity::Even,
        }
    }
}

/// 流控制选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowControlOption {
    None,
    Software,
    Hardware,
}

impl FlowControlOption {
    pub const ALL: [Self; 3] = [Self::None, Self::Software, Self::Hardware];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无 (None)",
            Self::Software => "软件 (XON/XOFF)",
            Self::Hardware => "硬件 (RTS/CTS)",
        }
    }

    pub fn to_serialport(self) -> FlowControl {
        match self {
            Self::None => FlowControl::None,
            Self::Software => FlowControl::Software,
            Self::Hardware => FlowControl::Hardware,
        }
    }
}

/// 发送换行符选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineEnding {
    None,
    Lf,
    Cr,
    CrLf,
}

impl LineEnding {
    pub const ALL: [Self; 4] = [Self::None, Self::Lf, Self::Cr, Self::CrLf];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无",
            Self::Lf => "LF (\\n)",
            Self::Cr => "CR (\\r)",
            Self::CrLf => "CRLF (\\r\\n)",
        }
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::None => b"",
            Self::Lf => b"\n",
            Self::Cr => b"\r",
            Self::CrLf => b"\r\n",
        }
    }
}

/// 串口连接参数。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialConfig {
    pub port_name: String,
    pub baud_rate: u32,
    pub data_bits: DataBitsOption,
    pub stop_bits: StopBitsOption,
    pub parity: ParityOption,
    pub flow_control: FlowControlOption,
}

impl Default for SerialConfig {
    fn default() -> Self {
        Self {
            port_name: String::new(),
            baud_rate: 115200,
            data_bits: DataBitsOption::Eight,
            stop_bits: StopBitsOption::One,
            parity: ParityOption::None,
            flow_control: FlowControlOption::None,
        }
    }
}

/// 枚举到的串口设备信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortItem {
    pub port_name: String,
    pub description: String,
}

impl PortItem {
    /// 生成下拉列表展示文本。
    pub fn display_text(&self) -> String {
        if self.description.is_empty() {
            self.port_name.clone()
        } else {
            format!("{} — {}", self.port_name, self.description)
        }
    }
}

/// 日志条目方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogDirection {
    Rx,
    Tx,
    Sys,
}

/// 单条串口日志记录。
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: DateTime<Local>,
    pub direction: LogDirection,
    pub raw_bytes: Vec<u8>,
    pub message: Option<String>,
}

impl LogEntry {
    pub fn rx(bytes: Vec<u8>) -> Self {
        Self {
            timestamp: Local::now(),
            direction: LogDirection::Rx,
            raw_bytes: bytes,
            message: None,
        }
    }

    pub fn tx(bytes: Vec<u8>) -> Self {
        Self {
            timestamp: Local::now(),
            direction: LogDirection::Tx,
            raw_bytes: bytes,
            message: None,
        }
    }

    pub fn sys(message: impl Into<String>) -> Self {
        Self {
            timestamp: Local::now(),
            direction: LogDirection::Sys,
            raw_bytes: Vec::new(),
            message: Some(message.into()),
        }
    }

    /// 格式化单条日志内容。
    pub fn format_content(&self, hex_mode: bool) -> String {
        if let Some(msg) = &self.message {
            return msg.clone();
        }
        if hex_mode {
            bytes_to_hex(&self.raw_bytes)
        } else {
            bytes_to_display_text(&self.raw_bytes)
        }
    }

    /// 格式化完整文本行（用于复制或导出文件）。
    pub fn format_line(&self, hex_mode: bool, show_timestamp: bool) -> String {
        let dir = match self.direction {
            LogDirection::Rx => "RX",
            LogDirection::Tx => "TX",
            LogDirection::Sys => "SYS",
        };
        let content = self.format_content(hex_mode);
        if show_timestamp {
            format!(
                "[{}] [{}] {}",
                self.timestamp.format("%H:%M:%S%.3f"),
                dir,
                content
            )
        } else {
            format!("[{}] {}", dir, content)
        }
    }
}

/// 快捷指令（预设宏）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickCommand {
    pub name: String,
    pub payload: String,
    pub is_hex: bool,
    pub line_ending: LineEnding,
}

impl Default for QuickCommand {
    fn default() -> Self {
        Self {
            name: "新指令".to_string(),
            payload: String::new(),
            is_hex: false,
            line_ending: LineEnding::CrLf,
        }
    }
}

/// 持久化应用配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub serial: SerialConfig,
    pub hex_display: bool,
    pub hex_send: bool,
    pub show_timestamp: bool,
    pub show_tx: bool,
    pub auto_scroll: bool,
    pub line_ending: LineEnding,
    pub repeat_interval_ms: u64,
    pub dark_mode: bool,
    pub show_quick_panel: bool,
    pub quick_commands: Vec<QuickCommand>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            serial: SerialConfig::default(),
            hex_display: false,
            hex_send: false,
            show_timestamp: true,
            show_tx: true,
            auto_scroll: true,
            line_ending: LineEnding::CrLf,
            repeat_interval_ms: 1000,
            dark_mode: true,
            show_quick_panel: true,
            quick_commands: vec![
                QuickCommand {
                    name: "AT 测试".to_string(),
                    payload: "AT".to_string(),
                    is_hex: false,
                    line_ending: LineEnding::CrLf,
                },
                QuickCommand {
                    name: "查询版本".to_string(),
                    payload: "AT+GMR".to_string(),
                    is_hex: false,
                    line_ending: LineEnding::CrLf,
                },
                QuickCommand {
                    name: "HEX 帧示例".to_string(),
                    payload: "AA 55 01 00 0D 0A".to_string(),
                    is_hex: true,
                    line_ending: LineEnding::None,
                },
            ],
        }
    }
}

impl AppConfig {
    /// 获取跨平台配置文件路径。
    pub fn config_path() -> Option<PathBuf> {
        #[cfg(target_os = "windows")]
        {
            std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .map(|p| p.join("srdbg").join("config.json"))
        }
        #[cfg(target_os = "macos")]
        {
            std::env::var_os("HOME").map(PathBuf::from).map(|p| {
                p.join("Library")
                    .join("Application Support")
                    .join("srdbg")
                    .join("config.json")
            })
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .map(|p| p.join("srdbg").join("config.json"))
        }
    }

    /// 从磁盘加载配置，失败时返回默认配置。
    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&content).unwrap_or_default()
    }

    /// 将当前配置保存到磁盘。
    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path().ok_or_else(|| "无法确定配置文件路径".to_string())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| format!("序列化配置失败: {e}"))?;
        fs::write(path, json).map_err(|e| format!("写入配置文件失败: {e}"))
    }
}

/// 将字节数组格式化为大写空格分隔的 HEX 字符串。
pub fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(3));
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

/// 解析用户输入的 HEX 字符串。
/// 支持空格、逗号、分号、换行、制表符以及可选的 `0x`/`0X` 前缀。
pub fn parse_hex(input: &str) -> Result<Vec<u8>, String> {
    let cleaned = input
        .replace("0x", " ")
        .replace("0X", " ")
        .replace([',', ';', '-', ':', '\t', '\r', '\n'], " ");

    let mut bytes = Vec::new();
    for token in cleaned.split_whitespace() {
        if !token.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("包含非法十六进制字符: \"{token}\""));
        }
        if token.len() % 2 == 1 {
            // 单个十六进制字符补前导 0，如 "A" -> "0A"；奇数长度多位字符串报错
            if token.len() == 1 {
                let b = u8::from_str_radix(token, 16)
                    .map_err(|_| format!("无法解析字节: \"{token}\""))?;
                bytes.push(b);
            } else {
                return Err(format!("十六进制片段长度必须为偶数: \"{token}\""));
            }
        } else {
            for i in (0..token.len()).step_by(2) {
                let part = &token[i..i + 2];
                let b = u8::from_str_radix(part, 16)
                    .map_err(|_| format!("无法解析字节: \"{part}\""))?;
                bytes.push(b);
            }
        }
    }
    Ok(bytes)
}

/// 将字节数组转换为适合界面显示的可读文本（合法 UTF-8 正常解码，非法字节与控制字符转义为 `\xHH`）。
pub fn bytes_to_display_text(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                push_escaped_str(&mut out, valid);
                break;
            }
            Err(err) => {
                let (valid, after_valid) = rest.split_at(err.valid_up_to());
                if !valid.is_empty() {
                    if let Ok(s) = std::str::from_utf8(valid) {
                        push_escaped_str(&mut out, s);
                    }
                }
                let invalid_len = err.error_len().unwrap_or(after_valid.len());
                for &b in &after_valid[..invalid_len] {
                    let _ = write!(&mut out, "\\x{b:02X}");
                }
                rest = &after_valid[invalid_len..];
            }
        }
    }
    out
}

fn push_escaped_str(out: &mut String, s: &str) {
    use std::fmt::Write;

    for ch in s.chars() {
        match ch {
            '\n' | '\r' | '\t' => out.push(ch),
            c if c.is_control() => {
                let _ = write!(out, "\\x{:02X}", c as u32);
            }
            c => out.push(c),
        }
    }
}

/// 根据发送模式与换行符选项构建待发送字节序列。
pub fn build_payload(input: &str, hex_mode: bool, line_ending: LineEnding) -> Result<Vec<u8>, String> {
    let mut data = if hex_mode {
        parse_hex(input)?
    } else {
        input.as_bytes().to_vec()
    };
    data.extend_from_slice(line_ending.bytes());
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bytes_to_hex() {
        assert_eq!(bytes_to_hex(&[]), "");
        assert_eq!(bytes_to_hex(&[0x00, 0x0A, 0xFF]), "00 0A FF");
    }

    #[test]
    fn test_parse_hex_valid_formats() {
        assert_eq!(parse_hex("AA 55 01 0D 0A").unwrap(), vec![0xAA, 0x55, 0x01, 0x0D, 0x0A]);
        assert_eq!(parse_hex("0x01,0x02;0X0a").unwrap(), vec![0x01, 0x02, 0x0A]);
        assert_eq!(parse_hex("DEADBEEF").unwrap(), vec![0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(parse_hex("a b c").unwrap(), vec![0x0A, 0x0B, 0x0C]);
        assert_eq!(parse_hex("   \n\t  ").unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn test_parse_hex_invalid() {
        assert!(parse_hex("GG").is_err());
        assert!(parse_hex("123").is_err());
    }

    #[test]
    fn test_build_payload() {
        assert_eq!(
            build_payload("AT", false, LineEnding::CrLf).unwrap(),
            b"AT\r\n".to_vec()
        );
        assert_eq!(
            build_payload("01 02", true, LineEnding::None).unwrap(),
            vec![0x01, 0x02]
        );
    }

    #[test]
    fn test_bytes_to_display_text() {
        assert_eq!(bytes_to_display_text(b"hello\r\n"), "hello\r\n");
        assert_eq!(bytes_to_display_text(&[b'A', 0x00, 0x1B, b'B']), "A\\x00\\x1BB");
        assert_eq!(bytes_to_display_text(&[0xAA, 0x55, 0x01]), "\\xAAU\\x01");
        assert_eq!(bytes_to_display_text("串口测试".as_bytes()), "串口测试");
    }
}
