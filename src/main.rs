use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arboard::Clipboard;
use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIconBuilder};

const MAX_HISTORY: usize = 20;
const POLL_INTERVAL_MS: u64 = 500;

fn main() {
    let history: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let should_quit = Arc::new(Mutex::new(false));

    // 创建托盘菜单
    let menu = Menu::new();
    let show_item = MenuItem::new("显示窗口", true, None);
    let quit_item = MenuItem::new("退出", true, None);
    let _ = menu.append(&show_item);
    let _ = menu.append(&quit_item);

    let show_id = show_item.id().clone();
    let quit_id = quit_item.id().clone();

    // 创建托盘图标（必须在主线程）
    let icon = create_icon();
    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("剪贴板历史管理器")
        .with_icon(icon)
        .build()
        .expect("无法创建系统托盘图标");

    // 启动剪贴板监听线程
    let hist_clone = history.clone();
    std::thread::spawn(move || {
        let mut clipboard = Clipboard::new().expect("无法访问剪贴板");
        let mut last_text = String::new();
        loop {
            if let Ok(text) = clipboard.get_text() {
                if !text.is_empty() && text != last_text {
                    last_text = text.clone();
                    let mut hist = hist_clone.lock().unwrap();
                    // 去重：已存在则移到最前
                    hist.retain(|item| item != &text);
                    hist.insert(0, text);
                    if hist.len() > MAX_HISTORY {
                        hist.truncate(MAX_HISTORY);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
        }
    });

    // 配置窗口
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([420.0, 520.0])
            .with_title("剪贴板历史管理器"),
        ..Default::default()
    };

    let hist_for_app = history.clone();
    let quit_for_app = should_quit.clone();

    eframe::run_native(
        "clipboard-history",
        options,
        Box::new(move |_cc| {
            Ok(Box::new(ClipboardApp {
                history: hist_for_app,
                should_quit: quit_for_app,
                show_id,
                quit_id,
                search_query: String::new(),
                status_msg: None,
            }))
        }),
    )
    .expect("应用启动失败");
}

struct ClipboardApp {
    history: Arc<Mutex<Vec<String>>>,
    should_quit: Arc<Mutex<bool>>,
    show_id: tray_icon::menu::MenuId,
    quit_id: tray_icon::menu::MenuId,
    search_query: String,
    status_msg: Option<(String, Instant)>,
}

impl eframe::App for ClipboardApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 处理托盘菜单事件
        if let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.show_id {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else if event.id == self.quit_id {
                *self.should_quit.lock().unwrap() = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
        }

        // 拦截窗口关闭 -> 最小化到托盘
        if ctx.input(|i| i.viewport().close_requested()) {
            if !*self.should_quit.lock().unwrap() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }

        // 定期重绘以处理托盘事件和剪贴板更新
        ctx.request_repaint_after(Duration::from_millis(300));

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Clipboard History");
            ui.separator();

            // 搜索栏
            ui.horizontal(|ui| {
                ui.label("Search:");
                ui.text_edit_singleline(&mut self.search_query);
                if ui.button("Clear").clicked() {
                    self.search_query.clear();
                }
            });
            ui.separator();

            // 状态提示
            if let Some((ref msg, time)) = self.status_msg {
                if time.elapsed() < Duration::from_secs(2) {
                    ui.colored_label(egui::Color32::from_rgb(50, 200, 50), msg);
                    ui.separator();
                } else {
                    self.status_msg = None;
                }
            }

            // 历史列表
            let history = self.history.lock().unwrap().clone();
            if history.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    ui.label("No clipboard records yet.");
                    ui.label("Copy some text and it will appear here.");
                });
            } else {
                let query = self.search_query.to_lowercase();
                let mut copied = None;
                let mut to_delete = None;

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (idx, item) in history.iter().enumerate() {
                            if !query.is_empty() && !item.to_lowercase().contains(&query) {
                                continue;
                            }

                            let preview: String = item
                                .chars()
                                .take(100)
                                .collect::<String>()
                                .replace('\n', " ");
                            let preview = if item.len() > 100 {
                                format!("{}...", preview)
                            } else {
                                preview
                            };

                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("{:>2}.", idx + 1))
                                        .monospace()
                                        .color(egui::Color32::GRAY),
                                );
                                let btn = ui.button(&preview).on_hover_text("Click to copy");
                                if btn.clicked() {
                                    copied = Some(item.clone());
                                }
                                if ui.small_button("X").on_hover_text("Delete").clicked() {
                                    to_delete = Some(idx);
                                }
                            });
                            ui.separator();
                        }
                    });

                // 处理复制
                if let Some(text) = copied {
                    if let Ok(mut clipboard) = Clipboard::new() {
                        if clipboard.set_text(&text).is_ok() {
                            self.status_msg =
                                Some(("Copied!".to_string(), Instant::now()));
                        }
                    }
                }

                // 处理删除
                if let Some(idx) = to_delete {
                    self.history.lock().unwrap().remove(idx);
                }
            }

            // 底部栏
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Clear All").clicked() {
                        self.history.lock().unwrap().clear();
                    }
                    ui.label(format!("{} / {} records", history.len(), MAX_HISTORY));
                });
            });
        });
    }
}

/// 程序化生成一个简单的托盘图标
fn create_icon() -> Icon {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let in_board = x >= 4 && x < 28 && y >= 6 && y < 30;
            let in_clip = x >= 11 && x < 21 && y >= 2 && y < 10;
            let in_line1 = x >= 8 && x < 24 && y >= 13 && y < 15;
            let in_line2 = x >= 8 && x < 20 && y >= 18 && y < 20;
            let in_line3 = x >= 8 && x < 22 && y >= 23 && y < 25;
            if in_clip {
                rgba[idx] = 100;
                rgba[idx + 1] = 100;
                rgba[idx + 2] = 100;
                rgba[idx + 3] = 255;
            } else if in_line1 || in_line2 || in_line3 {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else if in_board {
                rgba[idx] = 70;
                rgba[idx + 1] = 130;
                rgba[idx + 2] = 230;
                rgba[idx + 3] = 255;
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("无法创建图标")
}
