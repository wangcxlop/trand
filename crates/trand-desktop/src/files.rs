use std::{fs::File, path::PathBuf};

use eframe::egui::{self, Color32, RichText, Ui};
use tokio::{sync::oneshot, task::JoinHandle};

use crate::{MUTED, TEAL, action, hint, room::Room};

const MAX_FILES: usize = 1024;

struct Entry {
    path: PathBuf,
    name: String,
    bytes: u64,
}

struct Picker {
    result: oneshot::Receiver<Vec<PathBuf>>,
    task: JoinHandle<()>,
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub struct Files {
    entries: Vec<Entry>,
    picker: Option<Picker>,
    pub warning: String,
    submitting: bool,
}

impl Files {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        if self.submitting {
            self.warning = "正在提交文件，请稍后再添加。".into();
            return;
        }
        let mut messages = Vec::new();
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let result = (|| -> anyhow::Result<Entry> {
                let meta = path.metadata()?;
                anyhow::ensure!(!meta.is_dir(), "暂不支持文件夹");
                anyhow::ensure!(meta.is_file(), "仅支持普通文件");
                let file = File::open(&path)?;
                let bytes = file.metadata()?.len();
                let canonical = path.canonicalize()?;
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| anyhow::anyhow!("文件名无效"))?
                    .to_owned();
                Ok(Entry {
                    path: canonical,
                    name,
                    bytes,
                })
            })();
            match result {
                Ok(entry) if self.entries.iter().any(|e| e.path == entry.path) => {
                    if messages.len() < 3 {
                        messages.push(format!("{name}：已在列表中"));
                    }
                }
                Ok(_) if self.entries.len() >= MAX_FILES => {
                    messages.push("每次最多准备 1024 个文件，请分批发送。".into());
                    break;
                }
                Ok(entry) => self.entries.push(entry),
                Err(error) => {
                    if messages.len() < 3 {
                        messages.push(format!("{name}：{error}"));
                    }
                }
            }
        }
        self.warning = messages.join("；");
    }

    pub fn dropped(&mut self, files: Vec<egui::DroppedFile>) {
        let no_path = files.iter().any(|f| f.path.is_none());
        self.add(files.into_iter().filter_map(|f| f.path));
        if no_path {
            if !self.warning.is_empty() {
                self.warning.push('；');
            }
            self.warning
                .push_str("部分项目没有本地文件路径，请先保存到电脑再添加。");
        }
    }

    pub fn poll(&mut self) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        match picker.result.try_recv() {
            Ok(paths) => {
                self.picker = None;
                if !paths.is_empty() {
                    self.add(paths);
                }
            }
            Err(oneshot::error::TryRecvError::Empty) => (),
            Err(oneshot::error::TryRecvError::Closed) => {
                self.picker = None;
                self.warning = "文件选择器未能完成，请重试。".into();
            }
        }
    }

    fn pick(&mut self) {
        let (tx, result) = oneshot::channel();
        let task = tokio::spawn(async move {
            let paths = rfd::AsyncFileDialog::new()
                .pick_files()
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|f| f.path().to_owned())
                .collect();
            let _ = tx.send(paths);
        });
        self.picker = Some(Picker { result, task });
    }

    pub fn finish_submission(&mut self, accepted: bool) {
        self.submitting = false;
        if accepted {
            self.entries.clear();
            self.warning.clear();
        }
    }

    fn send(&mut self, room: &mut Room) {
        let paths = self
            .entries
            .iter()
            .map(|e| e.path.clone())
            .collect::<Vec<_>>();
        match room.send_files(&paths) {
            Ok(true) => self.finish_submission(true),
            Ok(false) => {
                self.submitting = true;
                self.warning.clear();
            }
            Err(error) => self.warning = error.to_string(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, mut room: Option<&mut Room>) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.picker.is_none() && !self.submitting,
                    egui::Button::new("选择文件"),
                )
                .clicked()
            {
                self.pick();
            }
            if self.is_empty() {
                hint(ui, "拖入文件到窗口，准备发送");
            } else {
                let bytes = self
                    .entries
                    .iter()
                    .fold(0u64, |n, e| n.saturating_add(e.bytes));
                ui.label(
                    RichText::new(format!(
                        "待发送 {} 项 · {}",
                        self.entries.len(),
                        size(bytes)
                    ))
                    .strong()
                    .color(TEAL),
                );
                if ui
                    .add_enabled(!self.submitting, egui::Button::new("清空列表"))
                    .clicked()
                {
                    self.entries.clear();
                }
            }
            if self.picker.is_some() {
                ui.spinner();
            }
        });
        if !self.is_empty() {
            let mut remove = None;
            egui::ScrollArea::vertical()
                .id_salt("pending_files")
                .max_height(90.)
                .show(ui, |ui| {
                    for (i, entry) in self.entries.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!self.submitting, egui::Button::new("移除").small())
                                .clicked()
                            {
                                remove = Some(i);
                            }
                            ui.add(egui::Label::new(&entry.name).truncate())
                                .on_hover_text(entry.path.display().to_string());
                            ui.label(RichText::new(size(entry.bytes)).color(MUTED).size(13.));
                        });
                    }
                });
            if let Some(i) = remove {
                self.entries.remove(i);
            }
            ui.horizontal_wrapped(|ui| {
                let enabled = !self.entries.is_empty()
                    && !self.submitting
                    && self.picker.is_none()
                    && room.as_ref().is_some_and(|r| r.can_send_files());
                if ui.add_enabled(enabled, action("发送文件")).clicked() {
                    self.send(room.as_mut().unwrap());
                }
                hint(
                    ui,
                    if self.submitting {
                        "正在准备发送请求…"
                    } else if room.as_ref().is_some_and(|r| r.connected.is_some()) {
                        "发送给当前连接设备 · 对方确认后才传输"
                    } else {
                        "请先连接设备，再点击发送"
                    },
                );
            });
        }
        if !self.warning.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(Color32::DARK_RED, &self.warning);
                if ui.small_button("关闭提示").clicked() {
                    self.warning.clear();
                }
            });
        }
    }
}

fn size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024. * 1024.))
    } else {
        format!("{:.2} GiB", bytes as f64 / (1024. * 1024. * 1024.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn until(mut check: impl FnMut() -> bool) {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !check() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn staged_batch_waits_for_send_and_survives_refusal_then_saves() {
        let ip = Some(std::net::Ipv4Addr::LOCALHOST.into());
        let mut sender = Room::start_on(None, ip);
        until(|| {
            assert!(sender.poll().is_none());
            !sender.invitation.is_empty()
        })
        .await;
        let mut receiver = Room::start_on(Some(sender.invitation.clone()), ip);
        // Do not poll the receiver yet: it has not enabled its batch extension.
        until(|| {
            assert!(sender.poll().is_none());
            sender.connected.is_some()
        })
        .await;
        let source = tempfile::tempdir().unwrap();
        let first = source.path().join("测试.txt");
        let empty = source.path().join("empty.bin");
        std::fs::write(&first, "拖入后等待发送").unwrap();
        std::fs::write(&empty, []).unwrap();
        let mut files = Files::default();
        files.add([first.clone(), empty.clone()]);
        assert_eq!(files.entries.len(), 2);
        assert!(sender.rows.is_empty());
        files.send(&mut sender);
        assert!(files.submitting);
        until(|| {
            assert!(sender.poll().is_none());
            if let Some(accepted) = sender.file_submission.take() {
                assert!(!accepted);
                files.finish_submission(accepted);
                return true;
            }
            false
        })
        .await;
        assert_eq!(files.entries.len(), 2);
        assert!(sender.warning.contains("批量支持"));
        until(|| {
            assert!(sender.poll().is_none());
            assert!(receiver.poll().is_none());
            receiver.connected.is_some()
        })
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(sender.poll().is_none() && receiver.poll().is_none());
        assert!(receiver.rows.is_empty());
        files.send(&mut sender);
        until(|| {
            assert!(sender.poll().is_none() && receiver.poll().is_none());
            if let Some(accepted) = sender.file_submission.take() {
                assert!(accepted);
                files.finish_submission(accepted);
            }
            files.is_empty() && receiver.cards.values().any(|c| c.view.offer)
        })
        .await;
        let dest = tempfile::tempdir().unwrap();
        let id = receiver
            .cards
            .values()
            .find(|c| c.view.offer)
            .unwrap()
            .view
            .id;
        receiver.batch_command(trand_core::batch::Command::Accept(
            id,
            vec![0, 1],
            dest.path().to_owned(),
        ));
        until(|| {
            assert!(sender.poll().is_none() && receiver.poll().is_none());
            sender
                .cards
                .values()
                .any(|c| !c.view.busy && c.view.rows.iter().all(|r| r.state == "已保存"))
        })
        .await;
        assert_eq!(
            std::fs::read(dest.path().join("测试.txt")).unwrap(),
            "拖入后等待发送".as_bytes()
        );
        assert_eq!(
            std::fs::metadata(dest.path().join("empty.bin"))
                .unwrap()
                .len(),
            0
        );
        files.add([first.clone()]);
        std::fs::remove_file(first).unwrap();
        files.send(&mut sender);
        assert_eq!(files.entries.len(), 1);
        assert!(files.warning.contains("文件无法读取"));
        sender.end();
        receiver.end();
    }

    #[test]
    fn mixed_drop_keeps_files_and_rejects_directories_duplicates_and_missing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("测试.txt");
        std::fs::write(&path, "hello").unwrap();
        let mut files = Files::default();
        files.dropped(vec![
            egui::DroppedFile {
                path: Some(path.clone()),
                ..Default::default()
            },
            egui::DroppedFile {
                path: Some(dir.path().to_owned()),
                ..Default::default()
            },
            egui::DroppedFile {
                path: Some(path.clone()),
                ..Default::default()
            },
            egui::DroppedFile::default(),
        ]);
        assert_eq!(files.entries.len(), 1);
        assert_eq!(files.entries[0].name, "测试.txt");
        assert_eq!(files.entries[0].bytes, 5);
        assert!(files.warning.contains("暂不支持文件夹"));
        assert!(files.warning.contains("已在列表中"));
        assert!(files.warning.contains("没有本地文件路径"));
        files.submitting = true;
        files.finish_submission(false);
        assert_eq!(files.entries.len(), 1);
        files.clear();
        assert!(files.entries.is_empty());
        assert_eq!(std::fs::read(path).unwrap(), b"hello");
    }

    #[tokio::test]
    async fn ending_session_discards_late_picker_results() {
        let mut files = Files::default();
        let (tx, result) = oneshot::channel();
        files.picker = Some(Picker {
            result,
            task: tokio::spawn(std::future::pending()),
        });
        files.clear();
        assert!(tx.send(vec![PathBuf::from("old-session")]).is_err());
        files.poll();
        assert!(files.entries.is_empty());
    }

    #[test]
    fn draft_is_bounded_and_large_files_are_only_referenced() {
        let dir = tempfile::tempdir().unwrap();
        let large = dir.path().join("large.bin");
        File::create(&large)
            .unwrap()
            .set_len(1024 * 1024 * 1024)
            .unwrap();
        let mut files = Files::default();
        files.add(std::iter::once(large).chain((1..=MAX_FILES).map(|i| {
            let path = dir.path().join(format!("{i}.bin"));
            File::create(&path).unwrap();
            path
        })));
        assert_eq!(files.entries.len(), MAX_FILES);
        assert_eq!(files.entries[0].bytes, 1024 * 1024 * 1024);
        assert!(files.warning.contains("最多准备 1024"));
        files.finish_submission(true);
        assert!(files.is_empty());
    }
}
