#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod files;
mod home;
mod qr;
mod room;
mod vault;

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
            .with_min_inner_size([570., 520.])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Trand",
        options,
        Box::new(|cc| {
            configure(&cc.egui_ctx);
            Ok(Box::new(App {
                home: None,
                room: None,
                runtime: Runtime::new()?,
                ticket: String::new(),
                notice: "",
                copied: None,
                files: files::Files::default(),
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
    home: Option<home::Home>,
    room: Option<Room>,
    runtime: Runtime,
    ticket: String,
    notice: &'static str,
    copied: Option<Instant>,
    files: files::Files,
}

impl App {
    fn clear(&mut self, ctx: &egui::Context, reason: &'static str) {
        if let Some(room) = self.room.take() {
            room.end();
        }
        self.ticket = String::new();
        self.copied = None;
        self.files.clear();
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
        if let Some(accepted) = self.room.as_mut().and_then(|r| r.file_submission.take()) {
            self.files.finish_submission(accepted);
        }
        self.files.poll();
        let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        if !dropped.is_empty() {
            self.files.dropped(dropped);
        }
        egui::TopBottomPanel::bottom("files")
            .frame(card(Color::WHITE, 12).corner_radius(0))
            .show(ctx, |ui| self.files.show(ui, self.room.as_mut()));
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
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("file_drop"),
            ));
            let rect = ctx.screen_rect().shrink(10.);
            painter.rect_filled(rect, 14., Color::from_rgba_unmultiplied(212, 244, 235, 245));
            painter.rect_stroke(
                rect,
                14.,
                egui::Stroke::new(2_f32, TEAL),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "松开以加入待发送列表\n文件夹暂不支持",
                egui::FontId::proportional(24.),
                TEAL,
            );
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        let _guard = self.runtime.enter();
        if let Some(r) = self.room.take() {
            r.end();
        }
    }
}

fn batch_panel(ui: &mut Ui, room: &mut Room) {
    use trand_core::batch::Command;
    if !room.warning.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(Color::DARK_RED, &room.warning);
            if ui.small_button("关闭").clicked() {
                room.warning.clear()
            }
        });
    }
    let active: Vec<_> = room
        .cards
        .values()
        .filter(|c| c.view.busy || c.view.offer)
        .collect();
    if let Some(first) = active.first() {
        ui.horizontal_wrapped(|ui| {
            if ui.button(format!("任务 {}  ›", active.len())).clicked() {
                room.panel = Some(first.view.id);
            }
            hint(ui, &first.view.summary);
        });
    }
    let Some(id) = room.panel else { return };
    let mut cmd = None;
    let mut folder = None;
    egui::SidePanel::right("batch_panel")
        .default_width(280.)
        .min_width(205.)
        .max_width(ui.available_width() * 0.49)
        .show_inside(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("传输任务");
                if ui.button("收起").clicked() {
                    room.panel = None
                }
            });
            egui::ScrollArea::horizontal()
                .id_salt("tabs")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for card in room.cards.values() {
                            let v = &card.view;
                            if ui
                                .selectable_label(
                                    v.id == id,
                                    format!(
                                        "{} {} 项 · {}",
                                        if v.mine { "发送" } else { "接收" },
                                        v.rows.len(),
                                        v.rows[0].name.chars().take(9).collect::<String>()
                                    ),
                                )
                                .clicked()
                            {
                                room.panel = Some(v.id)
                            }
                        }
                    });
                });
            let Some(card) = room.cards.get_mut(&id) else {
                return;
            };
            let v = &card.view;
            ui.label(&v.summary);
            if v.offer {
                ui.horizontal_wrapped(|ui| {
                    let mut all = card.selected.iter().all(|x| *x);
                    if ui.checkbox(&mut all, "全选").changed() {
                        card.selected.fill(all)
                    }
                    let indices = card
                        .selected
                        .iter()
                        .enumerate()
                        .filter_map(|(i, on)| on.then_some(i))
                        .collect::<Vec<_>>();
                    if ui
                        .add_enabled(
                            !room.picking && !indices.is_empty(),
                            egui::Button::new(format!("接收 {} 项…", indices.len())),
                        )
                        .clicked()
                    {
                        folder = Some(indices)
                    }
                    if ui.button("拒绝").clicked() {
                        cmd = Some(Command::Cancel(id, None))
                    }
                });
            } else if v.busy {
                if room.confirm == Some(id) {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("确认取消未完成项").clicked() {
                            cmd = Some(Command::Cancel(id, None));
                            room.confirm = None
                        }
                        if ui.button("继续传输").clicked() {
                            room.confirm = None
                        }
                    });
                } else if ui.button("取消全部").clicked() {
                    room.confirm = Some(id)
                }
            } else if v.retry && ui.button("重试失败项").clicked() {
                cmd = Some(Command::Retry(id))
            }
            ui.separator();
            egui::ScrollArea::vertical().id_salt(id).show(ui, |ui| {
                for (i, t) in v.rows.iter().enumerate() {
                    ui.push_id(i, |ui| {
                        if v.offer {
                            ui.checkbox(&mut card.selected[i], &t.name);
                        } else {
                            ui.label(&t.name);
                        }
                        ui.horizontal_wrapped(|ui| {
                            hint(ui, &t.state);
                            hint(
                                ui,
                                &t.size
                                    .map(|n| {
                                        format!(
                                            "{} / {} KiB",
                                            t.done.div_ceil(1024),
                                            n.div_ceil(1024)
                                        )
                                    })
                                    .unwrap_or_else(|| "大小未知".into()),
                            );
                            if t.cancel && ui.small_button("取消").clicked() {
                                cmd = Some(Command::Cancel(id, Some(i)))
                            }
                        });
                        if let Some(total) = t.size
                            && total > 0
                            && t.cancel
                        {
                            ui.add(
                                egui::ProgressBar::new(t.done as f32 / total as f32)
                                    .show_percentage(),
                            );
                        }
                        ui.separator();
                    });
                }
            });
        });
    if let Some(indices) = folder {
        room.folder(id, indices)
    }
    if let Some(c) = cmd {
        room.batch_command(c)
    }
}
fn conversation(ui: &mut Ui, room: &mut Room) -> bool {
    batch_panel(ui, room);
    let mut copied = false;
    let mut response = None;
    let width = ui.available_width();
    let height = (ui.available_height() - 195.).max(48.);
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
                                if let Some(id) = row.batch
                                    && let Some(card) = room.cards.get(&id)
                                {
                                    ui.label(&card.view.summary);
                                    if card.view.busy && card.view.percent >= 0 {
                                        ui.add(egui::ProgressBar::new(
                                            card.view.percent as f32 / 100.,
                                        ));
                                    }
                                    if ui
                                        .button(if card.view.offer {
                                            "选择接收文件"
                                        } else {
                                            "查看详情"
                                        })
                                        .clicked()
                                    {
                                        room.panel = Some(id)
                                    }
                                }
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

                if ui.add_enabled(enabled, action("发送文字")).clicked() || (enabled && shortcut)
                {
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
            home: None,
            room: None,
            runtime: Runtime::new().unwrap(),
            ticket: String::new(),
            notice: "",
            copied: None,
            files: files::Files::default(),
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
        let source = tempfile::NamedTempFile::new().unwrap();
        app.files.add([source.path().to_owned()]);
        assert!(!app.files.is_empty());
        app.room = Some(a);
        app.clear(&ctx, "已结束");
        assert!(app.room.is_none());
        assert!(app.files.is_empty());
        assert!(source.path().exists());
        wait_for(|| b.poll().is_some());
        b.end();
        let new_room = Room::start_on(None, ip);
        assert!(
            new_room.rows.is_empty() && new_room.draft.is_empty() && new_room.invitation.is_empty()
        );
        new_room.end();
    }
}
