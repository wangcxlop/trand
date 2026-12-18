#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod room;

use eframe::egui::{self, Color32 as Color, RichText as Text, Ui, vec2};
use room::Room;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use trand_core::chat::MAX_TEXT;

const TEAL: Color = Color::from_rgb(0, 108, 103);
const INK: Color = Color::from_rgb(22, 44, 61);
const MUTED: Color = Color::from_rgb(76, 99, 117);
const FOG: Color = Color::from_rgb(242, 246, 249);
const MINT: Color = Color::from_rgb(212, 244, 235);

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([780., 660.])
            .with_min_inner_size([570., 520.]),
        ..Default::default()
    };
    eframe::run_native(
        "Trand",
        options,
        Box::new(|cc| {
            configure(&cc.egui_ctx);
            Ok(Box::new(App {
                room: None,
                runtime: Runtime::new()?,
                ticket: String::new(),
                notice: "",
                copied: None,
            }))
        }),
    )
}

fn configure(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for path in [
        "C:/Windows/Fonts/msyh.ttc",
        "/System/Library/Fonts/STHeiti Light.ttc",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk".into(), egui::FontData::from_owned(bytes).into());
            for family in fonts.families.values_mut() {
                family.push("cjk".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_visuals(egui::Visuals::light());
    ctx.style_mut(|s| {
        s.visuals.override_text_color = Some(INK);
        s.visuals.selection.bg_fill = MINT;
        s.visuals.extreme_bg_color = FOG;
        s.spacing.item_spacing = vec2(10., 9.);
        s.spacing.button_padding = vec2(14., 7.);
        s.text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(16.));
        s.text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(15.));
    });
}

fn card(color: Color, pad: i8) -> egui::Frame {
    egui::Frame::new()
        .fill(color)
        .corner_radius(14)
        .inner_margin(pad)
}

fn action(label: &str) -> egui::Button<'_> {
    egui::Button::new(Text::new(label).color(Color::WHITE))
        .fill(TEAL)
        .corner_radius(9)
        .min_size(vec2(94., 36.))
}

fn hint(ui: &mut Ui, s: &str) {
    ui.label(Text::new(s).color(MUTED).size(14.));
}

fn header(ui: &mut Ui, status: &str, active: bool) -> bool {
    let mut end = false;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(38., 38.), egui::Sense::hover());
        ui.painter().rect_filled(rect, 11., TEAL);
        for d in [-1., 1.] {
            ui.painter().arrow(
                rect.center() + vec2(-10. * d, -5. * d),
                vec2(20. * d, 0.),
                (2.2, Color::WHITE),
            );
        }
        ui.label(Text::new("Trand").size(26.).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if active {
                end = ui.button("结束会话").clicked();
            }
            card(MINT, 7).show(ui, |ui| {
                ui.label(Text::new(status).color(TEAL).size(14.));
            });
        });
    });
    ui.add_space(14.);
    end
}

struct App {
    room: Option<Room>,
    runtime: Runtime,
    ticket: String,
    notice: &'static str,
    copied: Option<Instant>,
}

impl App {
    fn welcome(&mut self, ui: &mut Ui) {
        ui.add_space((ui.available_height() - 405.).max(0.) * 0.36);
        ui.vertical_centered(|ui| {
            ui.label(Text::new("临时会话").size(32.).strong());
            hint(ui, "在同一局域网内，与另一台设备互发文字和文件。");
        });
        ui.add_space(16.);
        let width = ui.available_width();
        ui.columns(2, |cols| {
            for (i, col) in cols.iter_mut().enumerate() {
                card(Color::WHITE, 18).show(col, |ui| {
                    ui.vertical(|ui| {
                        let w = width / 2. - 41.;
                        ui.set_width(w);
                        ui.label(
                            Text::new(if i == 0 {
                                "发起邀请"
                            } else {
                                "接受邀请"
                            })
                            .size(21.)
                            .strong(),
                        );
                        ui.add_space(4.);
                        ui.allocate_ui(vec2(w, 57.), |ui| {
                            if i == 0 {
                                hint(ui, "生成 5 分钟内有效的一次性邀请，仅私发给要连接的人。");
                            } else {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.ticket)
                                        .hint_text("粘贴对方的邀请")
                                        .char_limit(1025)
                                        .desired_width(f32::INFINITY)
                                        .margin(9.),
                                );
                            }
                        });
                        let label = if i == 0 {
                            "创建会话"
                        } else {
                            "加入会话"
                        };
                        if ui
                            .add_enabled(
                                i == 0 || !self.ticket.trim().is_empty(),
                                action(label).min_size(vec2(w, 40.)),
                            )
                            .clicked()
                        {
                            self.room =
                                Some(Room::start((i == 1).then(|| self.ticket.trim().to_owned())));
                        }
                    });
                });
            }
        });
        ui.add_space(10.);
        ui.vertical_centered(|ui| {
            if !self.notice.is_empty() {
                ui.label(Text::new(self.notice).color(TEAL));
            }
            hint(ui, "结束后双方清空会话，已保存的文件和剪贴板内容保留。");
            hint(ui, "Windows 公用网络下，建议由 Mac 创建会话。");
        });
        if self.room.is_some() {
            ui.ctx().request_repaint();
            self.ticket = String::new();
            self.notice = "";
            ui.ctx().data_mut(|d| d.clear());
        }
    }

    fn clear(&mut self, ctx: &egui::Context, reason: &'static str) {
        if let Some(room) = self.room.take() {
            room.end();
        }
        self.ticket = String::new();
        self.copied = None;
        self.notice = reason;
        // Drop TextEdit undo buffers as well as the application transcript.
        ctx.data_mut(|d| d.clear());
        ctx.request_repaint();
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        let handle = self.runtime.handle().clone();
        let _guard = handle.enter();
        if let Some(reason) = self.room.as_mut().and_then(Room::poll) {
            self.clear(ctx, reason);
        }
        if self.room.is_some() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        let mut end = false;
        egui::CentralPanel::default()
            .frame(card(FOG, 22).corner_radius(0))
            .show(ctx, |ui| {
                let Some(room) = &mut self.room else {
                    header(ui, "局域网直连", false);
                    self.welcome(ui);
                    return;
                };
                let online = room.connected.is_some();
                end = header(
                    ui,
                    if online {
                        "已连接 · 加密直连"
                    } else if room.hosting {
                        "等待加入"
                    } else {
                        "连接中"
                    },
                    true,
                );
                if end {
                    return;
                }
                let copied = self
                    .copied
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
                if !online {
                    ui.add_space(ui.available_height() * 0.2);
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        if room.invitation.is_empty() {
                            ui.heading("正在连接…");
                        } else {
                            ui.label(Text::new("等待另一台设备加入").size(25.));
                            hint(ui, "邀请 5 分钟内有效，仅限一台设备使用。");
                            if ui
                                .add(action(if copied { "已复制" } else { "复制邀请" }))
                                .clicked()
                            {
                                ctx.copy_text(room.invitation.clone());
                                self.copied = Some(Instant::now());
                            }
                            hint(ui, "把邀请私发给对方，请对方粘贴到「接受邀请」。");
                        }
                    });
                } else {
                    if conversation(ui, room) {
                        self.copied = Some(Instant::now());
                    }
                    ui.horizontal(|ui| {
                        if copied {
                            hint(ui, "已复制到剪贴板");
                        } else {
                            hint(ui, "仅保留最近 200 条 · 结束后清空");
                        }
                    });
                }
            });
        if end {
            self.clear(ctx, "会话已结束，内容已清空。");
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        let _guard = self.runtime.enter();
        if let Some(r) = self.room.take() {
            r.end();
        }
    }
}

fn conversation(ui: &mut Ui, room: &mut Room) -> bool {
    let mut copied = false;
    let mut response = None;
    let width = ui.available_width();
    let height = ui.available_height() - 195.;
    ui.allocate_ui(vec2(width, height), |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if room.rows.is_empty() {
                    ui.add_space(height * 0.32);
                    ui.vertical_centered(|ui| {
                        ui.heading("连接成功");
                        hint(ui, "发一段文字，或选择文件发送给对方。");
                    });
                }
                for (i, row) in room.rows.iter().enumerate() {
                    let align = if row.mine {
                        egui::Align::RIGHT
                    } else {
                        egui::Align::LEFT
                    };
                    ui.with_layout(egui::Layout::top_down(align), |ui| {
                        card(if row.mine { MINT } else { Color::WHITE }, 12).show(ui, |ui| {
                            ui.set_max_width(width * 0.72);
                            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                                if row.file {
                                    hint(
                                        ui,
                                        if row.mine {
                                            "发出的文件"
                                        } else {
                                            "收到的文件"
                                        },
                                    );
                                }
                                ui.add(egui::Label::new(&row.text).wrap().selectable(true));
                                ui.horizontal_wrapped(|ui| {
                                    hint(ui, if row.mine { "我" } else { "对方" });
                                    if let Some(p) = row.progress() {
                                        hint(ui, &format!("传输中 {p}%"));
                                    } else if !row.status.is_empty() {
                                        hint(ui, row.status);
                                    }
                                    if !row.file && ui.small_button("复制").clicked() {
                                        ui.ctx().copy_text(row.text.clone());
                                        copied = true;
                                    }
                                    if row.offer.is_some() {
                                        if ui.button("另存为").clicked() {
                                            response = Some((i, true));
                                        }
                                        if ui.button("拒绝").clicked() {
                                            response = Some((i, false));
                                        }
                                    }
                                });
                            });
                        });
                    });
                }
            });
    });
    if let Some((i, accept)) = response {
        room.respond(i, accept);
    }
    card(Color::WHITE, 12).show(ui, |ui| {
        let id = ui.make_persistent_id("composer");
        let shortcut = ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let input = egui::ScrollArea::vertical()
            .id_salt("draft")
            .max_height(76.)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut room.draft)
                        .hint_text("输入文字，Enter 换行")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .char_limit(MAX_TEXT + 1)
                        .id(id)
                        .frame(false),
                )
            })
            .inner;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !room.picking && room.rows.iter().filter(|r| r.busy && r.file).count() < 8,
                    egui::Button::new("选择文件"),
                )
                .clicked()
            {
                room.pick();
            }
            let valid = room.draft.len() <= MAX_TEXT;
            if !valid {
                ui.colored_label(Color::DARK_RED, "超过 64 KiB");
            } else {
                hint(
                    ui,
                    if cfg!(target_os = "macos") {
                        "⌘ + Enter 发送"
                    } else {
                        "Ctrl + Enter 发送"
                    },
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enabled = valid && !room.draft.trim().is_empty() && !room.sending;

                if ui.add_enabled(enabled, action("发送")).clicked() || (enabled && shortcut) {
                    room.send();
                    input.request_focus();
                }
            });
        });
    });
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn wait_for(mut check: impl FnMut() -> bool) {
        let start = Instant::now();
        while !check() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn end_drops_history_drafts_and_old_events() {
        let ip = Some(Ipv4Addr::LOCALHOST.into());
        let ctx = egui::Context::default();
        let mut app = App {
            room: None,
            runtime: Runtime::new().unwrap(),
            ticket: String::new(),
            notice: "",
            copied: None,
        };
        let handle = app.runtime.handle().clone();
        let _guard = handle.enter();
        let mut a = Room::start_on(None, ip);
        wait_for(|| {
            assert!(a.poll().is_none());
            !a.invitation.is_empty()
        });
        let mut b = Room::start_on(Some(a.invitation.clone()), ip);
        wait_for(|| {
            assert!(a.poll().is_none() && b.poll().is_none());
            a.connected.is_some() && b.connected.is_some()
        });
        assert!(a.invitation.is_empty());
        a.draft = "你好\n第二行".to_owned();
        a.send();
        wait_for(|| {
            assert!(a.poll().is_none() && b.poll().is_none());
            !a.sending && !b.rows.is_empty()
        });
        assert_eq!(a.rows[0].status, "已送达");
        assert_eq!(b.rows[0].text, "你好\n第二行");
        a.draft = "未发送".to_owned();
        app.room = Some(a);
        app.clear(&ctx, "已结束");
        assert!(app.room.is_none());
        wait_for(|| b.poll().is_some());
        b.end();
        let new_room = Room::start_on(None, ip);
        assert!(
            new_room.rows.is_empty() && new_room.draft.is_empty() && new_room.invitation.is_empty()
        );
        new_room.end();
    }
}
