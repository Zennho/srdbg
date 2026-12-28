//! 跨平台串口调试助手 GUI 主应用实现。

use crate::fonts::setup_fonts;
use crate::model::{
    build_payload, AppConfig, DataBitsOption, FlowControlOption, LineEnding, LogDirection,
    LogEntry, ParityOption, PortItem, QuickCommand, StopBitsOption, COMMON_BAUD_RATES,
};
use crate::serial_worker::{list_available_ports, SerialEvent, SerialSession};
use egui::{Color32, RichText, ScrollArea, Stroke};
use std::fs;
use std::time::{Duration, Instant};

/// 日志缓冲区最大条数，防止长时间高频接收导致内存无限增长。
const MAX_LOG_ENTRIES: usize = 20_000;
/// 发送历史最多保留条数。
const MAX_SEND_HISTORY: usize = 30;

/// 主应用状态。
pub struct SerialDebugApp {
    config: AppConfig,
    ports: Vec<PortItem>,
    session: Option<SerialSession>,
    custom_baud_text: String,

    // 控制线状态
    dtr: bool,
    rts: bool,
    cts: bool,
    dsr: bool,

    // 日志与统计
    logs: Vec<LogEntry>,
    rx_bytes: u64,
    tx_bytes: u64,
    filter_text: String,
    pause_display: bool,
    paused_buffer: Vec<LogEntry>,

    // 发送区状态
    send_input: String,
    send_history: Vec<String>,
    repeat_enabled: bool,
    repeat_interval_text: String,
    last_repeat_at: Option<Instant>,
    repeat_count: u64,

    // 快捷指令编辑状态
    new_cmd_name: String,
    new_cmd_payload: String,
    new_cmd_hex: bool,
    new_cmd_ending: LineEnding,

    // 状态提示与定时刷新
    status_banner: Option<(String, bool, Instant)>,
    last_port_scan: Instant,
    show_left_panel: bool,

    // 预览截图辅助状态（仅在设置 SRDBG_PREVIEW_OUT 时启用）
    is_preview: bool,
    preview_out_path: Option<String>,
    preview_frame_count: u32,
    preview_requested: bool,
}

impl SerialDebugApp {
    /// 初始化应用状态、加载配置与中文字体。
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        let mut config = AppConfig::load();
        let preview_out_path = std::env::var("SRDBG_PREVIEW_OUT").ok();
        let is_preview = preview_out_path.is_some();
        if is_preview {
            if let Ok(theme) = std::env::var("SRDBG_PREVIEW_THEME") {
                config.dark_mode = theme != "light";
            }
        }
        apply_theme(&cc.egui_ctx, config.dark_mode);

        let custom_baud_text = config.serial.baud_rate.to_string();
        let repeat_interval_text = config.repeat_interval_ms.to_string();

        let mut app = Self {
            config,
            ports: Vec::new(),
            session: None,
            custom_baud_text,
            dtr: true,
            rts: false,
            cts: false,
            dsr: false,
            logs: Vec::new(),
            rx_bytes: 0,
            tx_bytes: 0,
            filter_text: String::new(),
            pause_display: false,
            paused_buffer: Vec::new(),
            send_input: String::new(),
            send_history: Vec::new(),
            repeat_enabled: false,
            repeat_interval_text,
            last_repeat_at: None,
            repeat_count: 0,
            new_cmd_name: String::new(),
            new_cmd_payload: String::new(),
            new_cmd_hex: false,
            new_cmd_ending: LineEnding::CrLf,
            status_banner: None,
            last_port_scan: Instant::now(),
            show_left_panel: true,
            is_preview,
            preview_out_path,
            preview_frame_count: 0,
            preview_requested: false,
        };

        app.refresh_ports(false);
        app.push_log(LogEntry::sys("SRDBG 串口调试助手已就绪，请选择串口并点击“打开串口”。"));

        if app.preview_out_path.is_some() && std::env::var("SRDBG_PREVIEW_DEMO").is_ok() {
            app.populate_demo_logs();
        }
        app
    }

    fn populate_demo_logs(&mut self) {
        self.push_log(LogEntry::sys("已打开串口 /dev/cu.usbserial-0001（115200 bps, 8-N-1）"));
        let demo_entries: &[(bool, &[u8])] = &[
            (true, b"AT\r\n"),
            (false, b"OK\r\n"),
            (true, b"AT+GMR\r\n"),
            (false, b"AT version:3.2.0.0(ESP32-S3)\r\nSDK version:v5.1.2\r\nOK\r\n"),
            (true, b"AT+SENSOR?\r\n"),
            (false, b"+SENSOR: TEMP=26.4C, HUMI=48.2%, VBAT=3.84V\r\n"),
            (true, &[0xAA, 0x55, 0x01, 0x00, 0x0D, 0x0A]),
            (false, &[0xAA, 0x55, 0x81, 0x02, 0x10, 0x2F, 0x0D, 0x0A]),
        ];
        for &(is_tx, data) in demo_entries {
            if is_tx {
                self.tx_bytes += data.len() as u64;
                self.push_log(LogEntry::tx(data.to_vec()));
            } else {
                self.rx_bytes += data.len() as u64;
                self.push_log(LogEntry::rx(data.to_vec()));
            }
        }
        self.send_input = "AT+RST".to_string();
        self.cts = true;
        self.dsr = true;
        self.set_status("示例通信会话预览（/dev/cu.usbserial-0001 @ 115200 bps）", false);
    }

    fn set_status(&mut self, msg: impl Into<String>, is_error: bool) {
        self.status_banner = Some((msg.into(), is_error, Instant::now()));
    }

    fn push_log(&mut self, entry: LogEntry) {
        if self.pause_display && entry.direction == LogDirection::Rx {
            if self.paused_buffer.len() >= MAX_LOG_ENTRIES {
                let overflow = self.paused_buffer.len() + 1 - MAX_LOG_ENTRIES;
                self.paused_buffer.drain(0..overflow);
            }
            self.paused_buffer.push(entry);
            return;
        }
        if self.logs.len() >= MAX_LOG_ENTRIES {
            let overflow = self.logs.len() + 1 - MAX_LOG_ENTRIES;
            self.logs.drain(0..overflow);
        }
        self.logs.push(entry);
    }

    fn flush_paused_buffer(&mut self) {
        if !self.paused_buffer.is_empty() {
            let buffered = std::mem::take(&mut self.paused_buffer);
            for entry in buffered {
                if self.logs.len() >= MAX_LOG_ENTRIES {
                    self.logs.remove(0);
                }
                self.logs.push(entry);
            }
        }
    }

    fn refresh_ports(&mut self, notify: bool) {
        match list_available_ports() {
            Ok(ports) => {
                let changed = ports != self.ports;
                self.ports = ports;
                if self.config.serial.port_name.is_empty() {
                    if let Some(first) = self.ports.first() {
                        self.config.serial.port_name = first.port_name.clone();
                    }
                } else if !self
                    .ports
                    .iter()
                    .any(|p| p.port_name == self.config.serial.port_name)
                    && self.session.is_none()
                {
                    if let Some(first) = self.ports.first() {
                        self.config.serial.port_name = first.port_name.clone();
                    }
                }
                if notify {
                    self.set_status(format!("已扫描到 {} 个串口", self.ports.len()), false);
                } else if changed && !self.ports.is_empty() {
                    self.set_status(format!("串口列表已更新（{} 个可用）", self.ports.len()), false);
                }
            }
            Err(err) => {
                if notify {
                    self.set_status(err, true);
                }
            }
        }
        self.last_port_scan = Instant::now();
    }

    fn toggle_connection(&mut self) {
        if self.session.is_some() {
            self.disconnect(None);
            return;
        }

        // 解析自定义波特率输入
        match self.custom_baud_text.trim().parse::<u32>() {
            Ok(baud) if baud > 0 => self.config.serial.baud_rate = baud,
            _ => {
                self.set_status("波特率必须是大于 0 的整数", true);
                return;
            }
        }

        match SerialSession::open(&self.config.serial, self.dtr, self.rts) {
            Ok(session) => {
                let msg = format!(
                    "已打开串口 {}（{} bps, {}-{}-{}）",
                    session.port_name,
                    session.baud_rate,
                    self.config.serial.data_bits.label(),
                    match self.config.serial.parity {
                        ParityOption::None => "N",
                        ParityOption::Odd => "O",
                        ParityOption::Even => "E",
                    },
                    self.config.serial.stop_bits.label()
                );
                self.session = Some(session);
                self.push_log(LogEntry::sys(&msg));
                self.set_status(msg, false);
                let _ = self.config.save();
            }
            Err(err) => {
                self.push_log(LogEntry::sys(format!("连接失败: {err}")));
                self.set_status(err, true);
            }
        }
    }

    fn disconnect(&mut self, reason: Option<String>) {
        self.repeat_enabled = false;
        self.last_repeat_at = None;
        self.cts = false;
        self.dsr = false;
        if let Some(session) = self.session.take() {
            let name = session.port_name.clone();
            session.close();
            let msg = reason.unwrap_or_else(|| format!("已关闭串口 {name}"));
            let is_err = msg.contains("异常");
            self.push_log(LogEntry::sys(&msg));
            self.set_status(msg, is_err);
        }
    }

    fn send_bytes(&mut self, payload: Vec<u8>) -> bool {
        let Some(session) = &self.session else {
            self.set_status("串口尚未打开，无法发送", true);
            self.repeat_enabled = false;
            return false;
        };
        if payload.is_empty() {
            self.set_status("发送内容为空", true);
            return false;
        }
        match session.send(payload.clone()) {
            Ok(()) => {
                self.tx_bytes = self.tx_bytes.saturating_add(payload.len() as u64);
                if self.config.show_tx {
                    self.push_log(LogEntry::tx(payload));
                }
                true
            }
            Err(err) => {
                self.set_status(err.clone(), true);
                self.push_log(LogEntry::sys(err));
                self.repeat_enabled = false;
                false
            }
        }
    }

    fn send_current_input(&mut self, record_history: bool) {
        let raw = self.send_input.clone();
        match build_payload(&raw, self.config.hex_send, self.config.line_ending) {
            Ok(bytes) => {
                if self.send_bytes(bytes) && record_history && !raw.trim().is_empty() {
                    if self.send_history.first().map(String::as_str) != Some(raw.as_str()) {
                        self.send_history.insert(0, raw);
                        if self.send_history.len() > MAX_SEND_HISTORY {
                            self.send_history.truncate(MAX_SEND_HISTORY);
                        }
                    }
                }
            }
            Err(err) => {
                self.set_status(err, true);
                self.repeat_enabled = false;
            }
        }
    }

    fn send_quick_command(&mut self, cmd: &QuickCommand) {
        match build_payload(&cmd.payload, cmd.is_hex, cmd.line_ending) {
            Ok(bytes) => {
                let _ = self.send_bytes(bytes);
            }
            Err(err) => {
                self.set_status(format!("快捷指令 \"{}\" 无效: {err}", cmd.name), true);
            }
        }
    }

    fn export_logs(&mut self) {
        if self.logs.is_empty() {
            self.set_status("当前没有可导出的日志内容", true);
            return;
        }
        let default_name = format!(
            "srdbg_log_{}.txt",
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        );
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("文本日志", &["txt", "log"])
            .save_file()
        {
            let mut content = String::new();
            for entry in &self.logs {
                content.push_str(&entry.format_line(self.config.hex_display, self.config.show_timestamp));
                content.push('\n');
            }
            match fs::write(&path, content) {
                Ok(()) => self.set_status(format!("日志已导出到 {}", path.display()), false),
                Err(e) => self.set_status(format!("导出日志失败: {e}"), true),
            }
        }
    }

    fn poll_serial(&mut self) {
        let mut disconnect_reason = None;
        if let Some(session) = &self.session {
            for event in session.poll_events() {
                match event {
                    SerialEvent::Data(data) => {
                        self.rx_bytes = self.rx_bytes.saturating_add(data.len() as u64);
                        self.push_log(LogEntry::rx(data));
                    }
                    SerialEvent::Error(err) => {
                        self.set_status(err.clone(), true);
                        self.push_log(LogEntry::sys(err));
                    }
                    SerialEvent::Disconnected(reason) => {
                        disconnect_reason = Some(reason);
                    }
                    SerialEvent::SignalStatus { cts, dsr } => {
                        self.cts = cts;
                        self.dsr = dsr;
                    }
                }
            }
        }
        if let Some(reason) = disconnect_reason {
            self.disconnect(Some(reason));
        }

        // 处理定时循环发送
        if self.repeat_enabled {
            if self.session.is_none() {
                self.repeat_enabled = false;
            } else {
                let interval = Duration::from_millis(self.config.repeat_interval_ms.max(10));
                let should_send = match self.last_repeat_at {
                    None => true,
                    Some(t) => t.elapsed() >= interval,
                };
                if should_send {
                    self.last_repeat_at = Some(Instant::now());
                    self.repeat_count = self.repeat_count.saturating_add(1);
                    self.send_current_input(false);
                }
            }
        }

        // 未连接时每 2.5 秒自动检测串口热插拔
        if self.session.is_none() && self.last_port_scan.elapsed() >= Duration::from_millis(2500) {
            self.refresh_ports(false);
        }
    }

    fn render_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar")
            .exact_height(42.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    // 折叠左侧面板按钮
                    let left_label = if self.show_left_panel { "« 配置" } else { "» 配置" };
                    if ui
                        .button(left_label)
                        .on_hover_text("显示/隐藏串口配置面板")
                        .clicked()
                    {
                        self.show_left_panel = !self.show_left_panel;
                    }

                    ui.heading(RichText::new("SRDBG").strong().size(17.0));
                    ui.label(RichText::new("跨平台串口调试助手").weak().size(12.5));
                    ui.separator();

                    // 连接状态徽章
                    if let Some(session) = &self.session {
                        let badge_color = Color32::from_rgb(46, 204, 113);
                        ui.colored_label(
                            badge_color,
                            RichText::new(format!("● 已连接  {} @ {}", session.port_name, session.baud_rate))
                                .strong(),
                        );
                    } else {
                        ui.colored_label(Color32::from_rgb(149, 165, 166), "○ 未连接");
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // 主题切换
                        let theme_label = if self.config.dark_mode { "浅色主题" } else { "深色主题" };
                        if ui.button(theme_label).clicked() {
                            self.config.dark_mode = !self.config.dark_mode;
                            apply_theme(ctx, self.config.dark_mode);
                            let _ = self.config.save();
                        }

                        // 右侧快捷指令显隐
                        let quick_btn = if self.config.show_quick_panel {
                            "● 快捷指令"
                        } else {
                            "○ 快捷指令"
                        };
                        if ui.button(quick_btn).clicked() {
                            self.config.show_quick_panel = !self.config.show_quick_panel;
                            let _ = self.config.save();
                        }

                        ui.separator();

                        // 统计计数
                        if ui.small_button("清零").on_hover_text("重置收发字节计数").clicked() {
                            self.rx_bytes = 0;
                            self.tx_bytes = 0;
                            self.repeat_count = 0;
                        }
                        ui.label(
                            RichText::new(format!("TX: {} B", self.tx_bytes))
                                .monospace()
                                .color(Color32::from_rgb(97, 175, 239)),
                        );
                        ui.label(
                            RichText::new(format!("RX: {} B", self.rx_bytes))
                                .monospace()
                                .color(Color32::from_rgb(80, 200, 120)),
                        );
                    });
                });
            });
    }

    fn render_status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(26.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if let Some((msg, is_error, _)) = &self.status_banner {
                        let color = if *is_error {
                            Color32::from_rgb(235, 87, 87)
                        } else if self.config.dark_mode {
                            Color32::from_rgb(170, 195, 220)
                        } else {
                            Color32::from_rgb(52, 73, 94)
                        };
                        ui.colored_label(color, RichText::new(msg).size(12.0));
                    } else {
                        ui.label(RichText::new("就绪").weak().size(12.0));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("日志: {} 条", self.logs.len()))
                                .weak()
                                .size(11.5),
                        );
                        if self.pause_display {
                            ui.colored_label(
                                Color32::from_rgb(241, 196, 15),
                                RichText::new(format!("已暂停（缓存 {} 条）", self.paused_buffer.len()))
                                    .size(11.5),
                            );
                        }
                    });
                });
            });
    }

    fn render_left_panel(&mut self, ctx: &egui::Context) {
        if !self.show_left_panel {
            return;
        }
        egui::SidePanel::left("serial_config_panel")
            .resizable(true)
            .default_width(256.0)
            .min_width(220.0)
            .max_width(340.0)
            .show(ctx, |ui| {
                ScrollArea::vertical().show(ui, |ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new("串口参数").strong().size(14.0));
                    ui.separator();

                    let is_open = self.session.is_some();

                    // 端口选择
                    ui.horizontal(|ui| {
                        ui.label("端口");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(!is_open, egui::Button::new("刷新"))
                                .clicked()
                            {
                                self.refresh_ports(true);
                            }
                        });
                    });

                    let selected_port_label = self
                        .ports
                        .iter()
                        .find(|p| p.port_name == self.config.serial.port_name)
                        .map(PortItem::display_text)
                        .unwrap_or_else(|| {
                            if self.config.serial.port_name.is_empty() {
                                "未检测到可用串口".to_string()
                            } else {
                                self.config.serial.port_name.clone()
                            }
                        });

                    ui.add_enabled_ui(!is_open, |ui| {
                        egui::ComboBox::from_id_salt("port_combo")
                            .width(ui.available_width())
                            .selected_text(selected_port_label)
                            .show_ui(ui, |ui| {
                                if self.ports.is_empty() {
                                    ui.label("无可用串口");
                                }
                                for port in &self.ports {
                                    ui.selectable_value(
                                        &mut self.config.serial.port_name,
                                        port.port_name.clone(),
                                        port.display_text(),
                                    );
                                }
                            });

                        ui.add_space(6.0);
                        ui.label("波特率 (bps)");
                        ui.horizontal(|ui| {
                            let baud_edit = egui::TextEdit::singleline(&mut self.custom_baud_text)
                                .desired_width(110.0);
                            if ui.add(baud_edit).changed() {
                                if let Ok(v) = self.custom_baud_text.trim().parse::<u32>() {
                                    if v > 0 {
                                        self.config.serial.baud_rate = v;
                                    }
                                }
                            }
                            egui::ComboBox::from_id_salt("baud_preset_combo")
                                .width(ui.available_width())
                                .selected_text("预设")
                                .show_ui(ui, |ui| {
                                    for &baud in COMMON_BAUD_RATES {
                                        if ui
                                            .selectable_value(
                                                &mut self.config.serial.baud_rate,
                                                baud,
                                                baud.to_string(),
                                            )
                                            .clicked()
                                        {
                                            self.custom_baud_text = baud.to_string();
                                        }
                                    }
                                });
                        });

                        ui.add_space(6.0);
                        egui::Grid::new("serial_params_grid")
                            .num_columns(2)
                            .spacing([10.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("数据位");
                                egui::ComboBox::from_id_salt("data_bits_combo")
                                    .width(ui.available_width())
                                    .selected_text(self.config.serial.data_bits.label())
                                    .show_ui(ui, |ui| {
                                        for opt in DataBitsOption::ALL {
                                            ui.selectable_value(
                                                &mut self.config.serial.data_bits,
                                                opt,
                                                opt.label(),
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("停止位");
                                egui::ComboBox::from_id_salt("stop_bits_combo")
                                    .width(ui.available_width())
                                    .selected_text(self.config.serial.stop_bits.label())
                                    .show_ui(ui, |ui| {
                                        for opt in StopBitsOption::ALL {
                                            ui.selectable_value(
                                                &mut self.config.serial.stop_bits,
                                                opt,
                                                opt.label(),
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("校验位");
                                egui::ComboBox::from_id_salt("parity_combo")
                                    .width(ui.available_width())
                                    .selected_text(self.config.serial.parity.label())
                                    .show_ui(ui, |ui| {
                                        for opt in ParityOption::ALL {
                                            ui.selectable_value(
                                                &mut self.config.serial.parity,
                                                opt,
                                                opt.label(),
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("流控制");
                                egui::ComboBox::from_id_salt("flow_combo")
                                    .width(ui.available_width())
                                    .selected_text(self.config.serial.flow_control.label())
                                    .show_ui(ui, |ui| {
                                        for opt in FlowControlOption::ALL {
                                            ui.selectable_value(
                                                &mut self.config.serial.flow_control,
                                                opt,
                                                opt.label(),
                                            );
                                        }
                                    });
                                ui.end_row();
                            });
                    });

                    ui.add_space(10.0);
                    let btn_text = if is_open { "关闭串口" } else { "打开串口" };
                    let btn_color = if is_open {
                        Color32::from_rgb(200, 65, 65)
                    } else {
                        Color32::from_rgb(38, 138, 92)
                    };
                    let connect_btn = egui::Button::new(
                        RichText::new(btn_text).strong().color(Color32::WHITE).size(14.0),
                    )
                    .fill(btn_color);
                    if ui
                        .add_sized([ui.available_width(), 34.0], connect_btn)
                        .clicked()
                    {
                        self.toggle_connection();
                    }

                    ui.add_space(12.0);
                    ui.label(RichText::new("控制信号").strong().size(14.0));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut self.dtr, "DTR").changed() {
                            if let Some(session) = &self.session {
                                session.set_dtr(self.dtr);
                            }
                        }
                        if ui.checkbox(&mut self.rts, "RTS").changed() {
                            if let Some(session) = &self.session {
                                session.set_rts(self.rts);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        let cts_color = if self.cts {
                            Color32::from_rgb(46, 204, 113)
                        } else {
                            Color32::GRAY
                        };
                        let dsr_color = if self.dsr {
                            Color32::from_rgb(46, 204, 113)
                        } else {
                            Color32::GRAY
                        };
                        ui.colored_label(cts_color, if self.cts { "● CTS" } else { "○ CTS" });
                        ui.add_space(8.0);
                        ui.colored_label(dsr_color, if self.dsr { "● DSR" } else { "○ DSR" });
                    });

                    ui.add_space(12.0);
                    ui.label(RichText::new("接收显示").strong().size(14.0));
                    ui.separator();
                    if ui
                        .checkbox(&mut self.config.hex_display, "HEX 显示")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .checkbox(&mut self.config.show_timestamp, "显示时间戳")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .checkbox(&mut self.config.show_tx, "显示发送回显")
                        .changed()
                    {
                        let _ = self.config.save();
                    }
                    if ui
                        .checkbox(&mut self.config.auto_scroll, "自动滚动到底部")
                        .changed()
                    {
                        let _ = self.config.save();
                    }

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_sized([ui.available_width() * 0.5 - 4.0, 28.0], egui::Button::new("导出日志"))
                            .clicked()
                        {
                            self.export_logs();
                        }
                        if ui
                            .add_sized([ui.available_width(), 28.0], egui::Button::new("清空接收"))
                            .clicked()
                        {
                            self.logs.clear();
                            self.paused_buffer.clear();
                            self.set_status("已清空接收日志", false);
                        }
                    });
                });
            });
    }

    fn render_right_panel(&mut self, ctx: &egui::Context) {
        if !self.config.show_quick_panel {
            return;
        }
        egui::SidePanel::right("quick_commands_panel")
            .resizable(true)
            .default_width(248.0)
            .min_width(210.0)
            .max_width(380.0)
            .show(ctx, |ui| {
                ui.add_space(6.0);
                ui.label(RichText::new("快捷指令").strong().size(14.0));
                ui.separator();

                let mut send_idx: Option<usize> = None;
                let mut load_idx: Option<usize> = None;
                let mut delete_idx: Option<usize> = None;

                ScrollArea::vertical()
                    .id_salt("quick_cmd_scroll")
                    .max_height((ui.available_height() - 185.0).max(120.0))
                    .show(ui, |ui| {
                        for (idx, cmd) in self.config.quick_commands.iter().enumerate() {
                            egui::Frame::none()
                                .fill(if self.config.dark_mode {
                                    Color32::from_rgb(38, 42, 50)
                                } else {
                                    Color32::from_rgb(238, 241, 245)
                                })
                                .rounding(5.0)
                                .inner_margin(8.0)
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if self.config.dark_mode {
                                        Color32::from_rgb(56, 62, 74)
                                    } else {
                                        Color32::from_rgb(210, 216, 224)
                                    },
                                ))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&cmd.name).strong().size(12.5));
                                        let mode_tag = if cmd.is_hex { "HEX" } else { "ASCII" };
                                        ui.label(
                                            RichText::new(mode_tag)
                                                .small()
                                                .color(if cmd.is_hex {
                                                    Color32::from_rgb(229, 192, 123)
                                                } else {
                                                    Color32::from_rgb(152, 195, 121)
                                                }),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button("×")
                                                    .on_hover_text("删除指令")
                                                    .clicked()
                                                {
                                                    delete_idx = Some(idx);
                                                }
                                                if ui
                                                    .small_button("填")
                                                    .on_hover_text("填入发送区")
                                                    .clicked()
                                                {
                                                    load_idx = Some(idx);
                                                }
                                            },
                                        );
                                    });
                                    ui.label(
                                        RichText::new(&cmd.payload)
                                            .monospace()
                                            .size(11.5)
                                            .weak(),
                                    );
                                    ui.add_space(3.0);
                                    if ui
                                        .add_sized(
                                            [ui.available_width(), 22.0],
                                            egui::Button::new("发送"),
                                        )
                                        .clicked()
                                    {
                                        send_idx = Some(idx);
                                    }
                                });
                            ui.add_space(5.0);
                        }
                    });

                if let Some(idx) = send_idx {
                    let cmd = self.config.quick_commands[idx].clone();
                    self.send_quick_command(&cmd);
                }
                if let Some(idx) = load_idx {
                    let cmd = self.config.quick_commands[idx].clone();
                    self.send_input = cmd.payload;
                    self.config.hex_send = cmd.is_hex;
                    self.config.line_ending = cmd.line_ending;
                }
                if let Some(idx) = delete_idx {
                    self.config.quick_commands.remove(idx);
                    let _ = self.config.save();
                }

                ui.add_space(6.0);
                ui.separator();
                ui.label(RichText::new("添加快捷指令").strong().size(12.5));
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_cmd_name)
                        .hint_text("名称，例如：重启设备")
                        .desired_width(ui.available_width()),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_cmd_payload)
                        .hint_text("内容（ASCII 或 HEX）")
                        .font(egui::TextStyle::Monospace)
                        .desired_width(ui.available_width()),
                );
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.new_cmd_hex, "HEX");
                    egui::ComboBox::from_id_salt("new_cmd_ending")
                        .width(ui.available_width())
                        .selected_text(self.new_cmd_ending.label())
                        .show_ui(ui, |ui| {
                            for opt in LineEnding::ALL {
                                ui.selectable_value(&mut self.new_cmd_ending, opt, opt.label());
                            }
                        });
                });
                if ui
                    .add_sized([ui.available_width(), 26.0], egui::Button::new("＋ 添加"))
                    .clicked()
                {
                    let name = self.new_cmd_name.trim().to_string();
                    let payload = self.new_cmd_payload.trim().to_string();
                    if payload.is_empty() {
                        self.set_status("指令内容不能为空", true);
                    } else {
                        self.config.quick_commands.push(QuickCommand {
                            name: if name.is_empty() {
                                format!("指令 {}", self.config.quick_commands.len() + 1)
                            } else {
                                name
                            },
                            payload,
                            is_hex: self.new_cmd_hex,
                            line_ending: self.new_cmd_ending,
                        });
                        self.new_cmd_name.clear();
                        self.new_cmd_payload.clear();
                        let _ = self.config.save();
                        self.set_status("已添加快捷指令", false);
                    }
                }
            });
    }

    fn render_send_panel(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("send_panel")
            .resizable(true)
            .default_height(145.0)
            .min_height(118.0)
            .max_height(300.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                // 发送工具栏
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("发送区").strong().size(13.5));
                    ui.separator();

                    if ui
                        .checkbox(&mut self.config.hex_send, "HEX 发送")
                        .changed()
                    {
                        let _ = self.config.save();
                    }

                    ui.label("换行:");
                    egui::ComboBox::from_id_salt("line_ending_combo")
                        .width(96.0)
                        .selected_text(self.config.line_ending.label())
                        .show_ui(ui, |ui| {
                            for opt in LineEnding::ALL {
                                if ui
                                    .selectable_value(
                                        &mut self.config.line_ending,
                                        opt,
                                        opt.label(),
                                    )
                                    .changed()
                                {
                                    let _ = self.config.save();
                                }
                            }
                        });

                    ui.separator();
                    let repeat_changed = ui
                        .checkbox(&mut self.repeat_enabled, "定时发送")
                        .changed();
                    if repeat_changed {
                        if self.repeat_enabled {
                            if let Ok(ms) = self.repeat_interval_text.trim().parse::<u64>() {
                                self.config.repeat_interval_ms = ms.max(10);
                                let _ = self.config.save();
                            }
                            self.last_repeat_at = None;
                            self.repeat_count = 0;
                        }
                    }
                    let interval_edit =
                        egui::TextEdit::singleline(&mut self.repeat_interval_text)
                            .desired_width(56.0);
                    if ui.add(interval_edit).changed() {
                        if let Ok(ms) = self.repeat_interval_text.trim().parse::<u64>() {
                            self.config.repeat_interval_ms = ms.max(10);
                        }
                    }
                    ui.label("ms");
                    if self.repeat_count > 0 {
                        ui.label(RichText::new(format!("({}次)", self.repeat_count)).weak().small());
                    }

                    // 历史记录下拉
                    if !self.send_history.is_empty() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            egui::ComboBox::from_id_salt("send_history_combo")
                                .width(110.0)
                                .selected_text("历史记录")
                                .show_ui(ui, |ui| {
                                    for item in &self.send_history {
                                        let preview = if item.chars().count() > 28 {
                                            format!(
                                                "{}...",
                                                item.chars().take(28).collect::<String>()
                                            )
                                        } else {
                                            item.clone()
                                        };
                                        if ui.selectable_label(false, preview).clicked() {
                                            self.send_input = item.clone();
                                        }
                                    }
                                });
                        });
                    }
                });

                ui.add_space(4.0);
                // 输入框与发送按钮
                let avail_height = (ui.available_height() - 6.0).max(58.0);
                let send_btn_width = 92.0;
                ui.horizontal(|ui| {
                    let hint = if self.config.hex_send {
                        "输入十六进制字节（如 AA 55 01 0D 0A），支持 Ctrl/Cmd + Enter 发送"
                    } else {
                        "输入要发送的文本（如 AT+GMR），支持 Ctrl/Cmd + Enter 发送"
                    };
                    let editor_width = (ui.available_width() - send_btn_width - 8.0).max(160.0);
                    let editor = egui::TextEdit::multiline(&mut self.send_input)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(hint)
                        .desired_width(editor_width);
                    let resp = ui.add_sized([editor_width, avail_height], editor);

                    // 快捷键 Ctrl/Cmd + Enter 发送
                    if resp.has_focus()
                        && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
                    {
                        self.send_current_input(true);
                    }

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        let clear_h = 24.0;
                        let send_h = (avail_height - clear_h - 6.0).max(28.0);
                        let send_btn = egui::Button::new(
                            RichText::new("发送")
                                .strong()
                                .size(14.0)
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(47, 128, 237));
                        if ui.add_sized([send_btn_width, send_h], send_btn).clicked() {
                            self.send_current_input(true);
                        }
                        if ui
                            .add_sized([send_btn_width, clear_h], egui::Button::new("清空"))
                            .clicked()
                        {
                            self.send_input.clear();
                        }
                    });
                });
            });
    }

    fn render_receive_area(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            // 接收区顶部工具栏
            ui.horizontal(|ui| {
                ui.label(RichText::new("接收监视区").strong().size(13.5));
                ui.separator();

                ui.add(
                    egui::TextEdit::singleline(&mut self.filter_text)
                        .hint_text("过滤关键字...")
                        .desired_width(180.0),
                );
                if !self.filter_text.is_empty() && ui.small_button("清除").clicked() {
                    self.filter_text.clear();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("复制全部").clicked() {
                        let mut text = String::new();
                        for entry in &self.logs {
                            text.push_str(
                                &entry.format_line(self.config.hex_display, self.config.show_timestamp),
                            );
                            text.push('\n');
                        }
                        ui.output_mut(|o| o.copied_text = text);
                        self.set_status("已复制全部日志到剪贴板", false);
                    }

                    let pause_label = if self.pause_display { "继续显示" } else { "暂停显示" };
                    if ui.button(pause_label).clicked() {
                        self.pause_display = !self.pause_display;
                        if !self.pause_display {
                            self.flush_paused_buffer();
                        }
                    }

                    if ui.button("转 HEX 查看").on_hover_text("快速切换 ASCII / HEX 显示").clicked() {
                        self.config.hex_display = !self.config.hex_display;
                        let _ = self.config.save();
                    }
                });
            });
            ui.separator();

            let filter_lower = self.filter_text.trim().to_lowercase();
            let hex_mode = self.config.hex_display;
            let show_ts = self.config.show_timestamp;
            let dark = self.config.dark_mode;

            let bg_color = if dark {
                Color32::from_rgb(20, 23, 28)
            } else {
                Color32::from_rgb(250, 251, 253)
            };

            egui::Frame::none()
                .fill(bg_color)
                .rounding(4.0)
                .inner_margin(6.0)
                .show(ui, |ui| {
                    let text_area_size = ui.available_size();
                    ScrollArea::vertical()
                        .id_salt("rx_log_scroll")
                        .auto_shrink([false, false])
                        .max_height(text_area_size.y)
                        .stick_to_bottom(self.config.auto_scroll)
                        .show(ui, |ui| {
                            let mut matched_count = 0usize;
                            for entry in &self.logs {
                                let content = entry.format_content(hex_mode);
                                if !filter_lower.is_empty()
                                    && !content.to_lowercase().contains(&filter_lower)
                                {
                                    continue;
                                }
                                matched_count += 1;

                                let (tag, tag_color, text_color) = match entry.direction {
                                    LogDirection::Rx => (
                                        "RX",
                                        Color32::from_rgb(80, 200, 120),
                                        if dark {
                                            Color32::from_rgb(228, 234, 240)
                                        } else {
                                            Color32::from_rgb(30, 35, 42)
                                        },
                                    ),
                                    LogDirection::Tx => (
                                        "TX",
                                        Color32::from_rgb(97, 175, 239),
                                        if dark {
                                            Color32::from_rgb(165, 210, 250)
                                        } else {
                                            Color32::from_rgb(25, 90, 165)
                                        },
                                    ),
                                    LogDirection::Sys => (
                                        "SYS",
                                        Color32::from_rgb(229, 192, 123),
                                        if dark {
                                            Color32::from_rgb(200, 185, 145)
                                        } else {
                                            Color32::from_rgb(140, 100, 20)
                                        },
                                    ),
                                };

                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if show_ts {
                                        let ts = entry.timestamp.format("%H:%M:%S%.3f").to_string();
                                        ui.label(
                                            RichText::new(format!("[{ts}]"))
                                                .monospace()
                                                .size(12.0)
                                                .color(Color32::from_rgb(125, 133, 145)),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(format!("[{tag}]"))
                                            .monospace()
                                            .strong()
                                            .size(12.0)
                                            .color(tag_color),
                                    );
                                    let display_text = content.trim_end_matches(['\r', '\n']);
                                    ui.label(
                                        RichText::new(display_text)
                                            .monospace()
                                            .size(12.5)
                                            .color(text_color),
                                    );
                                });
                            }

                            if matched_count == 0 {
                                ui.add_space(16.0);
                                let hint = if filter_lower.is_empty() {
                                    "暂无数据，打开串口后收到的字节将显示在此处。"
                                } else {
                                    "没有匹配当前过滤条件的日志。"
                                };
                                ui.label(RichText::new(hint).weak());
                            }
                        });
                });
        });
    }
}

impl eframe::App for SerialDebugApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_serial();

        self.render_top_bar(ctx);
        self.render_status_bar(ctx);
        self.render_left_panel(ctx);
        self.render_right_panel(ctx);
        self.render_send_panel(ctx);
        self.render_receive_area(ctx);

        if let Some(out_path) = self.preview_out_path.clone() {
            let captured = ctx.input(|i| {
                i.events.iter().find_map(|ev| {
                    if let egui::Event::Screenshot { image, .. } = ev {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(image) = captured {
                let [w, h] = image.size;
                let mut buf = Vec::with_capacity(w * h * 3 + 32);
                use std::io::Write;
                let _ = write!(&mut buf, "P6\n{w} {h}\n255\n");
                for px in &image.pixels {
                    buf.push(px.r());
                    buf.push(px.g());
                    buf.push(px.b());
                }
                let _ = fs::write(&out_path, buf);
                self.preview_out_path = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.preview_frame_count += 1;
                if self.preview_frame_count >= 6 && !self.preview_requested {
                    self.preview_requested = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
                }
                ctx.request_repaint();
            }
            return;
        }

        // 根据连接状态控制重绘频率，兼顾实时性与低 CPU 占用
        if self.session.is_some() || self.repeat_enabled {
            ctx.request_repaint_after(Duration::from_millis(25));
        } else {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.disconnect(None);
        if !self.is_preview {
            let _ = self.config.save();
        }
    }
}

/// 切换深色 / 浅色专业工具主题。
fn apply_theme(ctx: &egui::Context, dark: bool) {
    let (pref, theme) = if dark {
        (egui::ThemePreference::Dark, egui::Theme::Dark)
    } else {
        (egui::ThemePreference::Light, egui::Theme::Light)
    };
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.widgets.inactive.rounding = egui::Rounding::same(4.0);
    visuals.widgets.hovered.rounding = egui::Rounding::same(4.0);
    visuals.widgets.active.rounding = egui::Rounding::same(4.0);
    if dark {
        visuals.panel_fill = Color32::from_rgb(28, 31, 38);
        visuals.window_fill = Color32::from_rgb(28, 31, 38);
    }
    ctx.set_theme(pref);
    ctx.set_visuals_of(theme, visuals.clone());
    ctx.set_visuals(visuals);
}
