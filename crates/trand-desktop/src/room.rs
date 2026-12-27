use std::sync::atomic::{AtomicU8, Ordering};
use std::{path::PathBuf, sync::Arc};
use tokio::{sync::mpsc, task::JoinSet};
use trand_core::chat::{Conversation, Incoming, Offer};

use std::collections::BTreeMap;
use trand_core::batch::{self, Command, Queue, Source, View};
enum Event {
    Invitation(String),
    Connected(Arc<Conversation>),
    Received(Incoming),
    Folder(u64, Vec<usize>, Option<PathBuf>),
    Finished(usize, &'static str),
    End(&'static str),
}

pub struct Row {
    pub batch: Option<u64>,
    pub mine: bool,
    pub text: String,
    pub file: bool,
    pub status: &'static str,
    pub offer: Option<Box<Offer>>,
    pub busy: bool,
    id: usize,
    progress: Arc<AtomicU8>,
}

impl Row {
    pub fn progress(&self) -> Option<u8> {
        let p = self.progress.load(Ordering::Relaxed);
        (self.busy && p > 0).then_some(p)
    }
}

fn track(progress: Arc<AtomicU8>) -> impl FnMut(u64, u64) {
    move |done, total| {
        progress.store(
            (done.saturating_mul(100) / total.max(1)).clamp(1, 100) as u8,
            Ordering::Relaxed,
        )
    }
}

pub struct BatchCard {
    pub view: View,
    pub selected: Vec<bool>,
}
pub struct Room {
    pub queue: Option<Queue>,
    pub cards: BTreeMap<u64, BatchCard>,
    pub panel: Option<u64>,
    pub confirm: Option<u64>,
    pub warning: String,
    pub invitation: String,
    pub draft: String,
    pub rows: Vec<Row>,
    pub sending: bool,
    pub connected: Option<Arc<Conversation>>,
    pub hosting: bool,
    pub picking: bool,
    pub file_submission: Option<bool>,
    submitting_files: bool,
    serial: usize,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    tasks: JoinSet<()>,
}

impl Room {
    pub fn start(ticket: Option<String>) -> Self {
        Self::open(ticket, None, None)
    }
    #[cfg(test)]
    pub fn start_on(ticket: Option<String>, ip: Option<std::net::IpAddr>) -> Self {
        Self::open(ticket, ip, None)
    }
    pub fn paired(peer: Conversation) -> Self {
        Self::open(None, None, Some(peer))
    }
    fn open(
        ticket: Option<String>,
        ip: Option<std::net::IpAddr>,
        peer: Option<Conversation>,
    ) -> Self {
        let (tx, rx) = mpsc::channel(24);
        let mut tasks = JoinSet::new();
        let hosting = ticket.is_none() && peer.is_none();
        let events = tx.clone();
        tasks.spawn(async move {
            let result = if let Some(peer) = peer {
                Ok(peer)
            } else if let Some(ticket) = ticket {
                Conversation::join(&ticket, ip).await
            } else {
                Conversation::host(ip, |t| {
                    let _ = events.try_send(Event::Invitation(t.to_owned()));
                    Ok(())
                })
                .await
            };
            let Ok(c) = result else {
                let reason = if hosting {
                    "邀请已过期或无法创建，请检查局域网后重试。"
                } else {
                    "无法加入，请检查邀请、网络或让另一端创建会话。"
                };
                let _ = events.send(Event::End(reason)).await;
                return;
            };
            let c = Arc::new(c);
            if events.send(Event::Connected(c.clone())).await.is_err() {
                return;
            }
            while let Ok(item) = c.next().await {
                if events.send(Event::Received(item)).await.is_err() {
                    return;
                }
            }
            let _ = events
                .send(Event::End("对方已离开或连接中断，会话已清空。"))
                .await;
        });
        Self {
            queue: None,
            cards: BTreeMap::new(),
            panel: None,
            confirm: None,
            warning: String::new(),
            invitation: String::new(),
            draft: String::new(),
            rows: vec![],
            sending: false,
            connected: None,
            hosting,
            picking: false,
            file_submission: None,
            submitting_files: false,
            serial: 0,
            tx,
            rx,
            tasks,
        }
    }

    fn add(
        &mut self,
        mine: bool,
        text: String,
        file: bool,
        status: &'static str,
        offer: Option<Box<Offer>>,
    ) -> usize {
        if self.rows.len() >= 200 {
            let i = self
                .rows
                .iter()
                .position(|r| !r.busy && r.offer.is_none())
                .unwrap_or(0);
            self.rows.remove(i);
        }
        self.serial += 1;
        self.rows.push(Row {
            batch: None,
            mine,
            text,
            file,
            status,
            offer,
            busy: mine,
            id: self.serial,
            progress: Arc::default(),
        });
        self.serial
    }

    pub fn poll(&mut self) -> Option<&'static str> {
        while let Some(done) = self.tasks.try_join_next() {
            if done.is_err() {
                return Some("会话异常结束，内容已清空。");
            }
        }
        for r in &mut self.rows {
            if r.offer.as_ref().is_some_and(|o| o.expired()) {
                r.offer = None;
                r.status = "已过期";
            }
        }
        for _ in 0..24 {
            let Ok(event) = self.rx.try_recv() else { break };
            match event {
                Event::End(s) => return Some(s),
                Event::Invitation(t) => self.invitation = t,
                Event::Connected(c) => {
                    self.invitation = String::new();
                    self.queue = Some(Queue::start(&c, None));
                    self.connected = Some(c);
                }
                Event::Received(Incoming::Text(t)) => {
                    self.add(false, t, false, "", None);
                }
                Event::Received(Incoming::File(f)) => {
                    if self
                        .rows
                        .iter()
                        .filter(|r| r.offer.is_some() || r.busy)
                        .count()
                        >= 8
                    {
                        self.tasks.spawn(async move {
                            let _ = f.decline().await;
                        });
                    } else {
                        self.add(
                            false,
                            format!("{}  ·  {} 字节", f.name(), f.bytes()),
                            true,
                            "等待接收",
                            Some(f),
                        );
                    }
                }
                Event::Folder(id, indices, path) => {
                    self.picking = false;
                    if let Some(dir) = path {
                        self.batch_command(Command::Accept(id, indices, dir))
                    }
                }
                Event::Finished(id, status) => {
                    if let Some(r) = self.rows.iter_mut().find(|r| r.id == id) {
                        if !r.file {
                            self.sending = false;
                        }
                        r.busy = false;
                        r.status = status;
                    }
                }
            }
        }

        while let Some(e) = self.queue.as_mut().and_then(|q| q.events.try_recv().ok()) {
            match e {
                batch::Event::Notice(s) => {
                    self.warning = s;
                    if self.submitting_files {
                        self.submitting_files = false;
                        self.file_submission = Some(false);
                    }
                }
                batch::Event::View(v) => {
                    let id = v.id;
                    if self.submitting_files && v.mine && !self.cards.contains_key(&id) {
                        self.submitting_files = false;
                        self.file_submission = Some(true);
                    }
                    if let Some(card) = self.cards.get_mut(&id) {
                        card.view = v;
                    } else {
                        self.add(v.mine, format!("{} 个文件", v.rows.len()), true, "", None);
                        self.rows.last_mut().unwrap().batch = Some(id);
                        self.cards.insert(
                            id,
                            BatchCard {
                                selected: vec![true; v.rows.len()],
                                view: v,
                            },
                        );
                    }
                    if let Some(r) = self.rows.iter_mut().find(|r| r.batch == Some(id)) {
                        let v = &self.cards[&id].view;
                        r.busy = v.busy || v.offer;
                    }
                }
                _ => (),
            }
        }
        self.cards
            .retain(|id, _| self.rows.iter().any(|r| r.batch == Some(*id)));
        None
    }
    pub fn folder(&mut self, id: u64, indices: Vec<usize>) {
        self.picking = true;
        let tx = self.tx.clone();
        self.tasks.spawn(async move {
            let path = rfd::AsyncFileDialog::new()
                .pick_folder()
                .await
                .map(|f| f.path().to_owned());
            let _ = tx.send(Event::Folder(id, indices, path)).await;
        });
    }
    pub fn batch_command(&mut self, cmd: Command) {
        self.warning.clear();
        if !self
            .queue
            .as_ref()
            .is_some_and(|q| q.input.try_send(cmd).is_ok())
        {
            self.warning = "队列不可用，请重试".into()
        }
    }
    pub fn send(&mut self) {
        let Some(c) = self.connected.clone() else {
            return;
        };
        let text = std::mem::take(&mut self.draft);
        let id = self.add(true, text.clone(), false, "发送中", None);
        self.sending = true;
        let tx = self.tx.clone();
        self.tasks.spawn(async move {
            let status = if c.send_text(&text).await.is_ok() {
                "已送达"
            } else {
                "未确认"
            };
            let _ = tx.send(Event::Finished(id, status)).await;
        });
    }

    pub fn can_send_files(&self) -> bool {
        self.connected.is_some()
            && !self.picking
            && !self.submitting_files
            && self.rows.iter().filter(|r| r.busy && r.file).count() < 8
    }

    // True means a single-file request was started. A batch is retained in the
    // local draft until the queue emits its new outgoing view or a refusal.
    pub fn send_files(&mut self, paths: &[PathBuf]) -> anyhow::Result<bool> {
        anyhow::ensure!(
            self.can_send_files(),
            "请等待当前任务完成或重新连接后再发送。"
        );
        anyhow::ensure!(!paths.is_empty(), "请先添加文件。");
        let sources = paths
            .iter()
            .map(|path| {
                std::fs::File::open(path).map_err(|_| {
                    anyhow::anyhow!("{}：文件无法读取，请移除后重试。", path.display())
                })?;
                Source::local(path.clone())
                    .map_err(|_| anyhow::anyhow!("{}：文件不可用，请移除后重试。", path.display()))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        if paths.len() == 1 {
            self.send_file(paths[0].clone());
            Ok(true)
        } else {
            let queue = self
                .queue
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("队列不可用，请稍后重试。"))?;
            queue
                .input
                .try_send(Command::Send(sources))
                .map_err(|_| anyhow::anyhow!("队列繁忙，请稍后重试。"))?;
            self.file_submission = None;
            self.submitting_files = true;
            self.warning.clear();
            Ok(false)
        }
    }

    fn send_file(&mut self, path: PathBuf) {
        let Some(c) = self.connected.clone() else {
            return;
        };
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let id = self.add(true, name, true, "等待对方接收", None);
        let progress = self.rows.last().unwrap().progress.clone();
        let tx = self.tx.clone();
        self.tasks.spawn(async move {
            let status = match c.send_file(&path, track(progress)).await {
                Ok(Some(_)) => "对方已保存",
                Ok(None) => "对方已拒绝",
                Err(_) => "发送失败或超时",
            };
            let _ = tx.send(Event::Finished(id, status)).await;
        });
    }

    pub fn respond(&mut self, i: usize, accept: bool) {
        let row = &mut self.rows[i];
        let Some(f) = row.offer.take() else { return };
        let tx = self.tx.clone();
        let id = row.id;
        let progress = row.progress.clone();
        row.busy = true;
        row.status = if accept { "接收中" } else { "拒绝中" };
        self.tasks.spawn(async move {
            let dest = if accept {
                rfd::AsyncFileDialog::new()
                    .set_file_name(f.name())
                    .save_file()
                    .await
            } else {
                None
            };
            let status = if let Some(file) = dest {
                match f.accept(file.path(), track(progress)).await {
                    Ok(_) => "已校验并保存",
                    Err(_) => "接收失败，请选择新文件名并重试",
                }
            } else {
                let _ = f.decline().await;
                "已拒绝"
            };
            let _ = tx.send(Event::Finished(id, status)).await;
        });
    }

    pub fn end(mut self) {
        self.tasks.abort_all();
        if let Some(c) = self.connected.take() {
            tokio::spawn(async move {
                c.close().await;
            });
        }
    }
}
