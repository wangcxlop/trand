use super::{Room, TEAL, Text, Ui, action, card, hint, qr, vault::SystemVault};
use eframe::egui::{self, Color32 as Color, TextureHandle};
use std::{
    sync::{Arc, mpsc as stdq},
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinHandle};
use trand_core::{
    chat::Conversation,
    nearby::{self, Action, Event, Peer},
};

enum Screen {
    List,
    Show(String, TextureHandle),
    Verify(String, String),
    Pending(&'static str),
    Camera(stdq::Receiver<qr::Scan>),
}
enum Update {
    State(Event),
    Connected(Box<Conversation>),
    Failed,
}
pub struct Home {
    task: JoinHandle<()>,
    tx: mpsc::Sender<Action>,
    inbox: stdq::Receiver<Update>,
    screen: Screen,
    name: String,
    trusted: Vec<String>,
    peers: Vec<Peer>,
    remember: bool,
    preview: Option<TextureHandle>,
    warning: &'static str,
    reset: bool,
    failed: bool,
}
impl Drop for Home {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Home {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(16);
        let (out, inbox) = stdq::channel();
        let task = tokio::spawn(async move {
            let result = nearby::run(None, Arc::new(SystemVault), rx, |event| {
                let _ = out.send(Update::State(event));
            })
            .await;
            let _ = out.send(match result {
                Ok(peer) => Update::Connected(Box::new(peer)),
                Err(_) => Update::Failed,
            });
        });
        Self {
            task,
            tx,
            inbox,
            screen: Screen::List,
            name: String::new(),
            trusted: vec![],
            peers: vec![],
            remember: false,
            preview: None,
            warning: "",
            reset: false,
            failed: false,
        }
    }
    fn send(&mut self, cmd: Action) {
        if self.tx.try_send(cmd).is_err() {
            self.warning = "操作未完成，请重新打开附近设备。";
        }
    }
    fn poll(&mut self, ui: &Ui) -> Option<Room> {
        while let Ok(update) = self.inbox.try_recv() {
            let event = match update {
                Update::Connected(c) => return Some(Room::paired(*c)),
                Update::Failed => {
                    self.failed = true;
                    self.warning = if matches!(self.screen, Screen::List) {
                        "附近发现不可用，请检查网络并重试。"
                    } else {
                        "未能配对。请重新出码、交换出码方或检查网络隔离。"
                    };
                    self.screen = Screen::List;
                    break;
                }
                Update::State(e) => e,
            };
            match event {
                Event::Profile { name, trusted } => {
                    self.name = name;
                    self.trusted = trusted;
                }
                Event::Devices { peers } => self.peers = peers,
                Event::Qr { ticket } => {
                    if let Some(image) = qr::render(&ticket) {
                        self.screen = Screen::Show(
                            ticket,
                            ui.ctx().load_texture(
                                "invitation",
                                image,
                                egui::TextureOptions::NEAREST,
                            ),
                        )
                    }
                }
                Event::Connecting { reverse } => {
                    self.screen = Screen::Pending(if reverse {
                        "正在尝试反向连接…"
                    } else {
                        "正在连接…"
                    })
                }
                Event::Verify { name, code } => self.screen = Screen::Verify(name, code),
                Event::Waiting => self.screen = Screen::Pending("等待对方确认…"),
                Event::Warning { message } => self.warning = message,
            }
        }
        if let Screen::Camera(rx) = &self.screen {
            match rx.try_recv() {
                Ok(qr::Scan::Preview(im)) => {
                    self.preview = Some(ui.ctx().load_texture(
                        "preview",
                        im,
                        egui::TextureOptions::LINEAR,
                    ))
                }
                Ok(qr::Scan::Found(s)) => {
                    self.screen = Screen::Pending("正在连接…");
                    self.send(Action::Scan(s));
                }
                Err(stdq::TryRecvError::Empty) => {}
                _ => {
                    self.screen = Screen::List;
                    self.warning = "相机不可用或扫描超时，可点选设备或粘贴邀请。";
                }
            }
        }
        None
    }

    fn list(&mut self, ui: &mut Ui, ticket: &mut String) -> Option<Room> {
        let mut room = None;
        ui.horizontal(|ui| {
            ui.label(Text::new("附近设备").size(24.).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.failed, action("扫一扫")).clicked() {
                    self.preview = None;
                    self.screen = Screen::Camera(qr::scan());
                }
                if ui.add_enabled(!self.failed, action("我的二维码")).clicked() {
                    self.send(Action::Show);
                }
            });
        });
        hint(ui, "打开时对局域网可见。选择一台设备开始临时会话。");
        if self.failed && ui.button("重新发现").clicked() {
            self.reset = true;
        }
        ui.add_space(6.);
        let mut dial = None;
        if self.peers.is_empty() {
            card(Color::WHITE, 16).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    hint(ui, "请在另一台设备上打开 Trand，或直接扫码连接。");
                });
            });
        }
        for peer in &self.peers {
            card(Color::WHITE, 12).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(Text::new(&peer.name).strong());
                    hint(ui, &format!("{} · {}", peer.platform, &peer.id[..6]));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("连接").clicked() {
                            dial = Some(peer.id.clone());
                        }
                    });
                });
            });
        }
        if let Some(id) = dial {
            self.send(Action::Dial(id));
        }
        ui.add_space(8.);
        card(Color::WHITE, 14).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label("本机昵称");
                ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(24));
                if ui
                    .add_enabled(
                        !self.name.trim().is_empty() && !self.failed,
                        egui::Button::new("保存"),
                    )
                    .clicked()
                {
                    self.send(Action::Rename(self.name.trim().into()));
                }
            });
            ui.collapsing(format!("可信设备  ·  {}", self.trusted.len()), |ui| {
                hint(ui, "双方都记住后，点选即可接通。忘记后需重新核对。");
                let mut remove = None;
                for (i, name) in self.trusted.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        if ui.small_button("忘记").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    self.send(Action::Forget(i));
                }
            });
        });
        ui.add_space(6.);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(ticket)
                    .hint_text("粘贴配对码或原版邀请")
                    .char_limit(1025)
                    .desired_width(ui.available_width() - 120.)
                    .margin(8.),
            );
            if ui
                .add_enabled(!ticket.trim().is_empty(), action("加入会话"))
                .clicked()
            {
                let s = ticket.trim().to_owned();
                if s.starts_with("trand-chat1-") {
                    room = Some(Room::start(Some(s)));
                } else if s.starts_with("trand-pair1-") {
                    self.send(Action::Scan(s));
                    ticket.clear();
                } else {
                    self.warning = "请粘贴有效的 Trand 邀请。";
                }
            }
        });
        if ui.link("创建原版文字邀请").clicked() {
            room = Some(Room::start(None));
        }
        hint(
            ui,
            "原版邀请仅交给信任的人，持有者可直接加入。结束后清空消息。",
        );
        room
    }

    fn draw(&mut self, ui: &mut Ui, ticket: &mut String) -> Option<Room> {
        if let Some(r) = self.poll(ui) {
            return Some(r);
        }
        if !self.warning.is_empty() {
            ui.colored_label(TEAL, self.warning);
        }
        if matches!(self.screen, Screen::List) {
            return self.list(ui, ticket);
        }
        let mut confirm = false;
        ui.vertical_centered(|ui| {
            match &self.screen {
                Screen::Show(s, t) => {
                    ui.heading("让对方使用 Trand 扫码");
                    let w = t.size()[0] as f32;
                    let side = ((ui.available_height() - 112.) / w).floor().clamp(3., 6.) * w;
                    ui.image((t.id(), egui::Vec2::splat(side)));
                    hint(ui, "5 分钟内有效，仅供本次连接");
                    if ui.button("复制配对码").clicked() {
                        ui.ctx().copy_text(s.clone());
                    }
                }
                Screen::Camera(_) => {
                    ui.heading("将对方的二维码放入画面");
                    if let Some(t) = &self.preview {
                        ui.add(egui::Image::new(t).max_height(300.));
                    } else {
                        ui.spinner();
                    }
                }
                Screen::Verify(name, code) => {
                    ui.add_space(44.);
                    ui.heading(format!("与 {name} 配对"));
                    hint(ui, "请核对两台设备上的数字，若不同请取消。");
                    ui.label(Text::new(code).size(50.).strong().color(TEAL));
                    ui.checkbox(&mut self.remember, "记住此设备，双方同意后可免确认连接");
                    confirm = ui.add(action("数字一致，同意连接")).clicked();
                }
                Screen::Pending(label) => {
                    ui.spinner();
                    ui.heading(*label);
                }
                Screen::List => {}
            }
            if ui.button("取消").clicked() {
                self.reset = true;
            }
        });
        if confirm {
            self.send(Action::Confirm(self.remember));
        }
        None
    }
}

impl super::App {
    pub(super) fn welcome(&mut self, ui: &mut Ui) {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        let home = self.home.get_or_insert_with(Home::new);
        let result = egui::ScrollArea::vertical()
            .show(ui, |ui| {
                if !self.notice.is_empty() {
                    ui.colored_label(TEAL, self.notice);
                }
                home.draw(ui, &mut self.ticket)
            })
            .inner;
        if home.reset || result.is_some() {
            self.room = result;
            self.home = None;
            self.ticket = String::new();
            self.notice = "";
            ui.ctx().data_mut(|d| d.clear());
            ui.ctx().request_repaint();
        }
    }
}
