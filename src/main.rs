use arboard::Clipboard;
use chrono::Local;
use eframe::egui;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use tray_item::TrayItem;

/// Maximum number of clipboard entries to keep
const MAX_ENTRIES: usize = 20;

/// Interval for polling clipboard changes (milliseconds)
const POLL_INTERVAL_MS: u64 = 500;

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

/// A single clipboard history entry
struct ClipboardEntry {
    text: String,
    time: String,
}

/// Messages from the clipboard monitor thread
enum ClipMsg {
    NewText(String),
}

/// Messages from the system tray
enum TrayMsg {
    Show,
}

// ---------------------------------------------------------------------------
// Clipboard monitor thread
// ---------------------------------------------------------------------------

fn spawn_clipboard_monitor(tx: mpsc::Sender<ClipMsg>) {
    thread::spawn(move || {
        let mut clipboard = match Clipboard::new() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Clipboard monitor: failed to init: {e}");
                return;
            }
        };
        let mut last_text = String::new();

        loop {
            if let Ok(text) = clipboard.get_text() {
                if !text.is_empty() && text != last_text {
                    last_text = text.clone();
                    if tx.send(ClipMsg::NewText(text)).is_err() {
                        break; // receiver dropped
                    }
                }
            }
            thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
        }
    });
}

// ---------------------------------------------------------------------------
// Application
// ---------------------------------------------------------------------------

struct ClipboardApp {
    entries: Vec<ClipboardEntry>,
    clipboard: Clipboard,
    clip_rx: mpsc::Receiver<ClipMsg>,
    tray_rx: mpsc::Receiver<TrayMsg>,
    toast_msg: String,
    toast_counter: u32,
}

impl ClipboardApp {
    fn new(
        clip_rx: mpsc::Receiver<ClipMsg>,
        tray_rx: mpsc::Receiver<TrayMsg>,
        clipboard: Clipboard,
    ) -> Self {
        Self {
            entries: Vec::new(),
            clipboard,
            clip_rx,
            tray_rx,
            toast_msg: String::new(),
            toast_counter: 0,
        }
    }

    /// Spawn system tray in a background thread
    fn spawn_tray(tray_tx: mpsc::Sender<TrayMsg>) {
        thread::spawn(move || {
            let mut tray = match TrayItem::new(
                "剪贴板历史",
                tray_item::IconSource::Resource("NSStatusAvailable"),
            ) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("Failed to create tray: {e}");
                    return;
                }
            };

            let tx_show = tray_tx.clone();
            let _ = tray.add_menu_item("显示窗口", move || {
                let _ = tx_show.send(TrayMsg::Show);
            });

            let _ = tray.add_menu_item("退出", || {
                std::process::exit(0);
            });

            // Keep thread alive so tray stays visible
            loop {
                thread::sleep(Duration::from_secs(1));
            }
        });
    }

    /// Process incoming messages from background threads
    fn handle_messages(&mut self, ctx: &egui::Context) {
        // Clipboard monitor messages
        while let Ok(msg) = self.clip_rx.try_recv() {
            match msg {
                ClipMsg::NewText(text) => {
                    // Skip duplicates of the most recent entry
                    if self.entries.first().is_some_and(|e| e.text == text) {
                        continue;
                    }
                    self.entries.insert(
                        0,
                        ClipboardEntry {
                            text,
                            time: Local::now().format("%H:%M:%S").to_string(),
                        },
                    );
                    if self.entries.len() > MAX_ENTRIES {
                        self.entries.truncate(MAX_ENTRIES);
                    }
                }
            }
        }

        // Tray messages
        while let Ok(msg) = self.tray_rx.try_recv() {
            match msg {
                TrayMsg::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
        }
    }

    /// Copy text to clipboard and show toast
    fn copy_to_clipboard(&mut self, text: &str) {
        if let Err(e) = self.clipboard.set_text(text.to_string()) {
            self.toast_msg = format!("复制失败: {e}");
        } else {
            self.toast_msg = "已复制到剪贴板 ✓".to_string();
        }
        self.toast_counter = self.toast_counter.wrapping_add(1);
    }

    /// Truncate text for display, preserving up to ~60 chars
    fn truncate(text: &str, max: usize) -> String {
        let one_line = text.replace('\n', " ↵ ");
        if one_line.chars().count() > max {
            format!("{}…", one_line.chars().take(max).collect::<String>())
        } else {
            one_line
        }
    }
}

// ---------------------------------------------------------------------------
// eframe::App implementation
// ---------------------------------------------------------------------------

impl eframe::App for ClipboardApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_messages(ctx);

        // Intercept close → hide to tray instead of exiting
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.request_discard("hide to tray");
        }

        // ---- Top panel: title bar + actions ----
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("📋 剪贴板历史");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("🗑 清空").clicked() {
                        self.entries.clear();
                        self.toast_msg.clear();
                    }
                    ui.label(format!("共 {} 条", self.entries.len()));
                });
            });
        });

        // ---- Central panel: clipboard entry list ----
        egui::CentralPanel::default().show(ctx, |ui| {
            if self.entries.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.label(
                        egui::RichText::new("暂无记录")
                            .size(18.0)
                            .color(egui::Color32::GRAY),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("复制文本后将自动出现在这里")
                            .color(egui::Color32::DARK_GRAY),
                    );
                });
                return;
            }

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for i in 0..self.entries.len() {
                        let display = Self::truncate(&self.entries[i].text, 60);
                        let time = self.entries[i].time.clone();
                        let text_for_copy = self.entries[i].text.clone();

                        egui::Frame::none()
                            .fill(ui.style().visuals.faint_bg_color)
                            .rounding(6.0)
                            .inner_margin(8.0)
                            .show(ui, |ui| {
                                let row_resp = ui.horizontal(|ui| {
                                    // Copy button
                                    let btn = ui.button("📋").on_hover_text("复制此项");

                                    // Text + timestamp
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(&display).monospace(),
                                        );
                                        ui.label(
                                            egui::RichText::new(&time)
                                                .small()
                                                .color(egui::Color32::GRAY),
                                        );
                                    });

                                    btn.clicked()
                                });

                                // Clicking anywhere in the row also copies
                                if row_resp.inner {
                                    self.copy_to_clipboard(&text_for_copy);
                                }
                            });

                        ui.add_space(2.0);
                    }
                });
        });

        // ---- Toast notification ----
        if !self.toast_msg.is_empty() {
            let id = egui::Id::new("toast").with(self.toast_counter);
            egui::Area::new(id)
                .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -20.0])
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgba_premultiplied(0, 0, 0, 200))
                        .rounding(8.0)
                        .inner_margin(egui::Margin::symmetric(16.0, 8.0))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(&self.toast_msg)
                                    .color(egui::Color32::WHITE),
                            );
                        });
                });
        }
    }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() -> eframe::Result {
    // Channels
    let (clip_tx, clip_rx) = mpsc::channel::<ClipMsg>();
    let (tray_tx, tray_rx) = mpsc::channel::<TrayMsg>();

    // Start clipboard monitor
    spawn_clipboard_monitor(clip_tx);

    // Start system tray
    ClipboardApp::spawn_tray(tray_tx);

    // Main thread clipboard instance (for copy-to-clipboard actions)
    let clipboard = Clipboard::new().expect("Failed to init clipboard");

    // eframe options
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([420.0, 600.0])
            .with_min_inner_size([320.0, 400.0])
            .with_title("剪贴板历史管理器"),
        ..Default::default()
    };

    eframe::run_native(
        "Clipboard History",
        options,
        Box::new(move |cc| {
            let _ = cc;
            Ok(Box::new(ClipboardApp::new(clip_rx, tray_rx, clipboard)))
        }),
    )
}
