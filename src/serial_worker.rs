//! 后台串口通信工作线程，负责非阻塞枚举、连接、收发与控制信号线。

use crate::model::{PortItem, SerialConfig};
use serialport::{SerialPort, SerialPortType};
use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// 枚举当前系统可用串口列表。
pub fn list_available_ports() -> Result<Vec<PortItem>, String> {
    let ports = serialport::available_ports().map_err(|e| format!("枚举串口失败: {e}"))?;
    let mut items: Vec<PortItem> = ports
        .into_iter()
        .map(|p| {
            let description = match p.port_type {
                SerialPortType::UsbPort(info) => {
                    let mut parts = Vec::new();
                    if let Some(m) = info.manufacturer.filter(|s| !s.trim().is_empty()) {
                        parts.push(m);
                    }
                    if let Some(prod) = info.product.filter(|s| !s.trim().is_empty()) {
                        parts.push(prod);
                    }
                    parts.push(format!("USB {:04X}:{:04X}", info.vid, info.pid));
                    parts.join(" ")
                }
                SerialPortType::PciPort => "PCI 串口".to_string(),
                SerialPortType::BluetoothPort => "蓝牙串口".to_string(),
                SerialPortType::Unknown => String::new(),
            };
            PortItem {
                port_name: p.port_name,
                description,
            }
        })
        .collect();
    items.sort_by(|a, b| a.port_name.cmp(&b.port_name));
    Ok(items)
}

/// UI 线程发送到后台串口线程的命令。
enum WorkerCommand {
    Send(Vec<u8>),
    SetDtr(bool),
    SetRts(bool),
    Close,
}

/// 后台串口线程回报给 UI 线程的事件。
#[derive(Debug)]
pub enum SerialEvent {
    Data(Vec<u8>),
    Error(String),
    Disconnected(String),
    SignalStatus { cts: bool, dsr: bool },
}

/// 正在运行的串口会话句柄。
pub struct SerialSession {
    cmd_tx: Sender<WorkerCommand>,
    event_rx: Receiver<SerialEvent>,
    handle: Option<JoinHandle<()>>,
    pub port_name: String,
    pub baud_rate: u32,
}

impl SerialSession {
    /// 打开指定串口并启动后台读写线程。
    pub fn open(config: &SerialConfig, dtr: bool, rts: bool) -> Result<Self, String> {
        if config.port_name.trim().is_empty() {
            return Err("请先选择一个串口".to_string());
        }

        let mut port = serialport::new(&config.port_name, config.baud_rate)
            .data_bits(config.data_bits.to_serialport())
            .stop_bits(config.stop_bits.to_serialport())
            .parity(config.parity.to_serialport())
            .flow_control(config.flow_control.to_serialport())
            .timeout(Duration::from_millis(30))
            .open()
            .map_err(|e| format!("打开串口 {} 失败: {e}", config.port_name))?;

        let _ = port.write_data_terminal_ready(dtr);
        let _ = port.write_request_to_send(rts);

        let (cmd_tx, cmd_rx) = mpsc::channel::<WorkerCommand>();
        let (event_tx, event_rx) = mpsc::channel::<SerialEvent>();
        let port_name = config.port_name.clone();
        let baud_rate = config.baud_rate;

        let handle = thread::Builder::new()
            .name(format!("srdbg-{}", port_name))
            .spawn(move || run_worker(port, cmd_rx, event_tx))
            .map_err(|e| format!("启动串口工作线程失败: {e}"))?;

        Ok(Self {
            cmd_tx,
            event_rx,
            handle: Some(handle),
            port_name,
            baud_rate,
        })
    }

    /// 异步发送数据到串口。
    pub fn send(&self, data: Vec<u8>) -> Result<(), String> {
        self.cmd_tx
            .send(WorkerCommand::Send(data))
            .map_err(|_| "串口线程已停止".to_string())
    }

    /// 设置 DTR 信号线电平。
    pub fn set_dtr(&self, enabled: bool) {
        let _ = self.cmd_tx.send(WorkerCommand::SetDtr(enabled));
    }

    /// 设置 RTS 信号线电平。
    pub fn set_rts(&self, enabled: bool) {
        let _ = self.cmd_tx.send(WorkerCommand::SetRts(enabled));
    }

    /// 非阻塞拉取当前队列中的所有事件。
    pub fn poll_events(&self) -> Vec<SerialEvent> {
        let mut events = Vec::new();
        while let Ok(evt) = self.event_rx.try_recv() {
            events.push(evt);
        }
        events
    }

    /// 关闭串口并等待后台线程退出。
    pub fn close(mut self) {
        let _ = self.cmd_tx.send(WorkerCommand::Close);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SerialSession {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(WorkerCommand::Close);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn run_worker(
    mut port: Box<dyn SerialPort>,
    cmd_rx: Receiver<WorkerCommand>,
    event_tx: Sender<SerialEvent>,
) {
    let mut buf = [0u8; 4096];
    let mut tick: u32 = 0;

    loop {
        // 1. 处理 UI 线程发来的控制/发送指令
        loop {
            match cmd_rx.try_recv() {
                Ok(WorkerCommand::Send(data)) => {
                    if let Err(e) = port.write_all(&data).and_then(|_| port.flush()) {
                        let _ = event_tx.send(SerialEvent::Error(format!("发送失败: {e}")));
                    }
                }
                Ok(WorkerCommand::SetDtr(val)) => {
                    if let Err(e) = port.write_data_terminal_ready(val) {
                        let _ = event_tx.send(SerialEvent::Error(format!("设置 DTR 失败: {e}")));
                    }
                }
                Ok(WorkerCommand::SetRts(val)) => {
                    if let Err(e) = port.write_request_to_send(val) {
                        let _ = event_tx.send(SerialEvent::Error(format!("设置 RTS 失败: {e}")));
                    }
                }
                Ok(WorkerCommand::Close) => return,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        // 2. 读取串口接收缓冲区
        match port.read(&mut buf) {
            Ok(n) if n > 0 => {
                if event_tx.send(SerialEvent::Data(buf[..n].to_vec())).is_err() {
                    return;
                }
            }
            Ok(_) => {}
            Err(ref e) if e.kind() == io::ErrorKind::TimedOut => {}
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => {
                let _ = event_tx.send(SerialEvent::Disconnected(format!("串口读取异常，已断开: {e}")));
                return;
            }
        }

        // 3. 定期采样 CTS/DSR 信号线状态（约每 300ms 一次）
        tick = tick.wrapping_add(1);
        if tick % 10 == 0 {
            let cts = port.read_clear_to_send().unwrap_or(false);
            let dsr = port.read_data_set_ready().unwrap_or(false);
            let _ = event_tx.send(SerialEvent::SignalStatus { cts, dsr });
        }
    }
}
