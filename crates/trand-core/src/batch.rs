//! Optional batch extension. Only the authenticated session owns this worker.
//! The first unidirectional stream carries bounded, ordered control frames.
//! Other unidirectional streams carry one attempt each. Legacy chat uses only
//! bidirectional streams, so it never sees a new item type.
use crate::{
    IDLE,
    chat::{Conversation, validate_name},
    transfer,
};
use anyhow::{Context, Result, ensure};
use iroh::endpoint::{Connection, RecvStream};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
    task::{AbortHandle, JoinSet},
    time::{Instant, timeout},
};

const HELLO: &[u8] = b"trand/batch/1";
const MAX_FRAME: usize = 1024 * 1024;
const LIMIT: usize = 1024;
const MIB: u64 = 1024 * 1024;
const TTL: Duration = Duration::from_secs(300);
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Entry {
    pub name: String,
    pub size: Option<u64>,
}
#[derive(Deserialize, Debug)]
pub struct Source {
    pub entry: Entry,
    pub path: PathBuf,
}
impl Source {
    pub fn local(path: PathBuf) -> Result<Self> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("invalid name")?
            .to_owned();
        let meta = path.metadata()?;
        ensure!(meta.is_file(), "not a file");
        Ok(Self {
            entry: Entry {
                name,
                size: Some(meta.len()),
            },
            path,
        })
    }
}
#[derive(Deserialize, Debug)]
pub enum Command {
    Send(Vec<Source>),
    Accept(u64, Vec<usize>, PathBuf),
    Cancel(u64, Option<usize>),
    Retry(u64),
    // Android uses document URIs, never sent to the peer.
    Io(u64, Option<String>),
}
#[derive(Serialize, Debug)]
pub enum Event {
    View(View),
    Notice(String),
    // ticket, source URI or destination tree, staging path, name, size, sending
    Prepare(u64, PathBuf, PathBuf, String, Option<u64>, bool),
    Save(u64, PathBuf, PathBuf, String),
    Release(u64),
}
#[derive(Serialize, Clone, Debug)]
pub struct Row {
    pub name: String,
    pub size: Option<u64>,
    pub done: u64,
    pub state: String,
    pub cancel: bool,
}
#[derive(Serialize, Clone, Debug)]
pub struct View {
    pub id: u64,
    pub mine: bool,
    pub offer: bool,
    pub busy: bool,
    pub retry: bool,
    pub summary: String,
    pub percent: i32,
    pub rows: Vec<Row>,
}
pub struct Queue {
    pub input: mpsc::Sender<Command>,
    pub events: mpsc::Receiver<Event>,
    worker: AbortHandle,
}
impl Drop for Queue {
    fn drop(&mut self) {
        self.worker.abort()
    }
}
impl Queue {
    pub fn start(c: &Conversation, cache: Option<PathBuf>) -> Self {
        Self::with_parallelism(c, cache, 3)
    }

    /// Negotiate the lower of the local and remote per-direction limits.
    pub fn with_parallelism(c: &Conversation, cache: Option<PathBuf>, limit: u8) -> Self {
        let (input, rx) = mpsc::channel(64);
        let (tx, events) = mpsc::channel(32);
        let conn = c.conn.clone();
        let worker = tokio::spawn(async move {
            if run(conn, cache, rx, tx.clone(), limit.clamp(1, 3))
                .await
                .is_err()
            {
                let _ = tx
                    .send(Event::Notice("批量通道已关闭，请重新连接".into()))
                    .await;
            }
        })
        .abort_handle();
        Self {
            input,
            events,
            worker,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Key(u64, usize, u32);
#[derive(Debug, Serialize, Deserialize)]
enum Wire {
    Offer(u64, Vec<Entry>),
    Select(u64, Vec<usize>),
    Cancel(u64, Option<usize>),
    Start(Key, u64),
    Permit(Key),
    Saved(Key, [u8; 32]),
    Failed(Key, bool),
    Retry(u64),
    Reset(Key),
}
enum Action {
    Connected(u8),
    Remote(Wire),
    Data(Key, RecvStream),
    Sent(Key, Result<[u8; 32]>),
    Received(Key, Result<[u8; 32]>),
}
async fn transport(
    conn: Connection,
    limit: u8,
    mut rx: mpsc::Receiver<Wire>,
    tx: mpsc::Sender<Action>,
) -> Result<()> {
    let mut send = conn.open_uni().await?;
    send.write_all(HELLO).await?;
    send.write_u8(limit).await?;
    let mut recv = conn.accept_uni().await?;
    let mut magic = [0; HELLO.len()];
    timeout(IDLE, recv.read_exact(&mut magic)).await??;
    ensure!(magic == HELLO, "wrong extension");
    let remote = timeout(IDLE, recv.read_u8()).await??;
    ensure!((1..=3).contains(&remote), "invalid parallelism");
    tx.send(Action::Connected(limit.min(remote))).await?;
    let writer = async {
        while let Some(frame) = rx.recv().await {
            let buf = serde_json::to_vec(&frame)?;
            ensure!(buf.len() <= MAX_FRAME, "oversized frame");
            timeout(IDLE, async {
                send.write_u32(buf.len() as u32).await?;
                send.write_all(&buf).await?;
                Ok::<_, anyhow::Error>(())
            })
            .await??;
        }
        Ok::<_, anyhow::Error>(())
    };
    let reader = async {
        loop {
            let len = recv.read_u32().await? as usize;
            ensure!(len <= MAX_FRAME, "oversized frame");
            let mut buf = vec![0; len];
            timeout(IDLE, recv.read_exact(&mut buf)).await??;
            tx.send(Action::Remote(serde_json::from_slice(&buf)?))
                .await?;
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    let data = async {
        loop {
            let mut stream = conn.accept_uni().await?;
            let key = timeout(IDLE, async {
                Ok::<_, anyhow::Error>(Key(
                    stream.read_u64().await?,
                    stream.read_u32().await? as usize,
                    stream.read_u32().await?,
                ))
            })
            .await;
            // Cancellation may reset an individual stream before the header arrives.
            if let Ok(Ok(key)) = key {
                tx.send(Action::Data(key, stream)).await?;
            }
        }
        #[allow(unreachable_code)]
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {r=writer=>r,r=reader=>r,r=data=>r}
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Pending,
    Queued,
    Preparing,
    Waiting,
    Transfer,
    Confirm,
    Saving,
    Done,
    Cancelled,
    Skipped,
    Failed,
}
impl State {
    fn active(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Waiting | Self::Transfer | Self::Confirm | Self::Saving
        )
    }
    fn label(self) -> &'static str {
        match self {
            Self::Pending => "待确认",
            Self::Queued => "排队中",
            Self::Preparing => "准备中",
            Self::Waiting => "等待传输",
            Self::Transfer => "传输中",
            Self::Confirm => "等待保存回执",
            Self::Saving => "保存中",
            Self::Done => "已保存",
            Self::Cancelled => "已取消",
            Self::Skipped => "未选择",
            Self::Failed => "失败",
        }
    }
}
struct Task {
    entry: Entry,
    path: PathBuf,
    state: State,
    attempt: u32,
    retries: u8,
    bytes: Arc<AtomicU64>,
    handle: Option<AbortHandle>,
    digest: Option<[u8; 32]>,
    ack: Option<[u8; 32]>,
    stage: Option<tempfile::TempDir>,
    io: Option<u64>,
    error: String,
    changed: Instant,
}
impl Task {
    fn new(source: Source) -> Self {
        Self {
            entry: source.entry,
            path: source.path,
            state: State::Pending,
            attempt: 0,
            retries: 0,
            bytes: Arc::default(),
            handle: None,
            digest: None,
            ack: None,
            stage: None,
            io: None,
            error: String::new(),
            changed: Instant::now(),
        }
    }
    fn large(&self) -> bool {
        self.entry.size.unwrap_or(u64::MAX) >= 256 * MIB
    }
    fn progress(&self) -> impl FnMut(u64, u64) + Send + 'static + use<> {
        let bytes = self.bytes.clone();
        move |n, _| {
            bytes.store(n, Ordering::Relaxed);
        }
    }
    fn transition(&mut self, s: State) {
        self.state = s;
        self.changed = Instant::now()
    }
    fn dispose(&mut self, events: &mut Vec<Event>) {
        if let Some(h) = self.handle.take() {
            h.abort()
        }
        if let Some(id) = self.io.take() {
            events.push(Event::Release(id))
        }
        self.stage = None;
    }
}
struct Batch {
    mine: bool,
    items: Vec<Task>,
    folder: PathBuf,
    created: Instant,
    dirty: bool,
    sample: (Instant, u64),
    rate: f64,
}
fn pretty(n: u64) -> String {
    if n < MIB {
        format!("{:.1} KiB", n as f64 / 1024.)
    } else {
        format!("{:.2} MiB", n as f64 / MIB as f64)
    }
}
impl Batch {
    fn new(mine: bool, files: Vec<Source>) -> Self {
        Self {
            mine,
            items: files.into_iter().map(Task::new).collect(),
            folder: PathBuf::new(),
            created: Instant::now(),
            dirty: true,
            sample: (Instant::now(), 0),
            rate: 0.,
        }
    }
    fn pending(&self) -> bool {
        self.items.iter().any(|t| t.state == State::Pending)
    }
    fn busy(&self) -> bool {
        self.items
            .iter()
            .any(|t| t.state.active() || t.state == State::Queued)
    }
    fn view(&mut self, id: u64) -> View {
        let mut done = 0u64;
        let mut size = 0u64;
        let mut unknown = 0;
        let mut count = 0;
        let mut saved = 0;
        let mut failed = 0;
        let mut cancelled = 0;
        let rows = self
            .items
            .iter()
            .map(|t| {
                let n = t.bytes.load(Ordering::Relaxed);
                match t.state {
                    State::Skipped => (),
                    State::Cancelled => cancelled += 1,
                    _ => {
                        count += 1;
                        done = done.saturating_add(n);
                        if let Some(v) = t.entry.size {
                            size = size.saturating_add(v)
                        } else {
                            unknown += 1
                        }
                        saved += usize::from(t.state == State::Done);
                        failed += usize::from(t.state == State::Failed);
                    }
                }
                let state = if t.state == State::Failed {
                    format!("失败 · {}", t.error)
                } else if t.retries > 0 && t.state == State::Queued {
                    format!("重试 {}/2", t.retries)
                } else {
                    t.state.label().to_owned()
                };
                Row {
                    name: t.entry.name.clone(),
                    size: t.entry.size,
                    done: n,
                    state,
                    cancel: (t.state.active() || t.state == State::Queued)
                        && t.state != State::Saving,
                }
            })
            .collect();
        let elapsed = self.sample.0.elapsed().as_secs_f64();
        if elapsed >= 0.25 {
            let speed = done.saturating_sub(self.sample.1) as f64 / elapsed;
            self.rate = if self.rate == 0. {
                speed
            } else {
                0.5 * self.rate + 0.5 * speed
            };
            self.sample = (Instant::now(), done);
        }
        let busy = self.busy();
        let offer = self.pending();
        let percent = if unknown > 0 {
            -1
        } else if size == 0 {
            if saved == count && count > 0 { 100 } else { 0 }
        } else {
            (100u128 * done as u128 / size as u128).min(100) as i32
        };
        let total = if unknown == 0 {
            pretty(size)
        } else {
            format!("{} + {unknown} 个未知", pretty(size))
        };
        let summary = if offer {
            format!("等待接收 · {count} 个文件 · {total}")
        } else if busy {
            let eta = if unknown == 0 && self.rate >= 1. && size > done {
                format!(
                    " · 剩余约 {:.0} 秒",
                    ((size - done) as f64 / self.rate).ceil()
                )
            } else {
                String::new()
            };
            let pct = if percent < 0 {
                String::new()
            } else {
                format!("{percent}% · ")
            };
            format!(
                "{pct}已保存 {saved}/{count} · {} / {total} · {}/s{eta}",
                pretty(done),
                pretty(self.rate as u64)
            )
        } else {
            format!(
                "已保存 {saved} · 失败 {failed} · 取消 {cancelled} · 未选 {}",
                self.items.len() - count - cancelled
            )
        };
        View {
            id,
            mine: self.mine,
            offer: offer && !self.mine,
            busy: busy || offer && self.mine,
            retry: !busy && failed > 0,
            summary,
            percent,
            rows,
        }
    }
}

struct Engine {
    conn: Connection,
    cache: Option<PathBuf>,
    batches: BTreeMap<u64, Batch>,
    limit: usize,
    wire: mpsc::Sender<Wire>,
    tx: mpsc::Sender<Action>,
    workers: JoinSet<()>,
    events: Vec<Event>,
    serial: u64,
}
fn validate(entries: &[Entry]) -> Result<()> {
    ensure!((1..=LIMIT).contains(&entries.len()), "invalid batch");
    let mut sum = 0u64;
    for entry in entries {
        validate_name(&entry.name)?;
        sum = sum
            .checked_add(entry.size.unwrap_or(0))
            .context("overflow")?;
    }
    ensure!(
        serde_json::to_vec(entries)?.len() < MAX_FRAME - 128,
        "manifest too big"
    );
    Ok(())
}
fn task(map: &mut BTreeMap<u64, Batch>, k: Key, mine: bool) -> Option<&mut Task> {
    let b = map.get_mut(&k.0)?;
    if b.mine != mine {
        return None;
    }
    let t = b.items.get_mut(k.1)?;
    if t.attempt != k.2 {
        return None;
    }
    b.dirty = true;
    Some(t)
}
fn select(b: &mut Batch, indices: Vec<usize>) {
    for i in indices {
        if let Some(t) = b.items.get_mut(i)
            && t.state == State::Pending
        {
            t.transition(State::Queued)
        }
    }
    for t in &mut b.items {
        if t.state == State::Pending {
            t.transition(State::Skipped)
        }
    }
    b.dirty = true;
}
fn save_unique(dir: &Path, source: &Path, name: &str) -> Result<String> {
    validate_name(name)?;
    let path = Path::new(name);
    let stem = path.file_stem().context("invalid name")?.to_string_lossy();
    let suffix = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut tmp = tempfile::TempPath::try_from_path(source)?;
    for n in 0..10000 {
        let name = if n == 0 {
            name.to_owned()
        } else {
            format!("{stem} ({n}){suffix}")
        };
        let target = dir.join(&name);
        if target.try_exists()? {
            continue;
        }
        match tmp.persist_noclobber(target) {
            Ok(()) => return Ok(name),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => tmp = e.path,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("too many duplicates")
}
impl Engine {
    fn insert(&mut self, id: u64, b: Batch) -> bool {
        if self.batches.contains_key(&id) {
            return false;
        }
        if self.batches.len() >= 32 {
            let old = self
                .batches
                .iter()
                .filter(|(_, v)| !v.busy() && !v.pending())
                .min_by_key(|(_, v)| v.created)
                .map(|(&i, _)| i);
            if let Some(i) = old {
                self.batches.remove(&i);
            } else {
                return false;
            }
        }
        self.batches.insert(id, b);
        true
    }
    fn command(&mut self, cmd: Command) -> Result<()> {
        match cmd {
            Command::Send(files) => {
                if self.limit == 0 {
                    self.events.push(Event::Notice(
                        "尚未检测到批量支持，请稍后重试或升级对方 Trand。仍可单独发送。".into(),
                    ));
                    return Ok(());
                }
                let entries: Vec<_> = files.iter().map(|s| s.entry.clone()).collect();
                if validate(&entries).is_err() {
                    self.events.push(Event::Notice(
                        "请检查文件名或分批发送（每批最多 1024 个）".into(),
                    ));
                    return Ok(());
                }
                let id = getrandom::u64().map_err(|_| anyhow::anyhow!("random"))? & i64::MAX as u64;
                if self.insert(id, Batch::new(true, files)) {
                    self.wire.try_send(Wire::Offer(id, entries))?
                } else {
                    self.events
                        .push(Event::Notice("批次过多，请等待已有任务完成".into()))
                }
            }
            Command::Accept(id, indices, folder) => {
                if let Some(b) = self.batches.get_mut(&id)
                    && !b.mine
                    && b.pending()
                    && !folder.as_os_str().is_empty()
                {
                    b.folder = folder;
                    select(b, indices.clone());
                    self.wire.try_send(Wire::Select(id, indices))?;
                }
            }
            Command::Cancel(id, i) => {
                self.cancel(id, i);
                self.wire.try_send(Wire::Cancel(id, i))?;
            }
            Command::Retry(id) => {
                if let Some(b) = self.batches.get(&id)
                    && !b.busy()
                {
                    if b.mine {
                        self.retry(id)?
                    } else {
                        self.wire.try_send(Wire::Retry(id))?
                    }
                }
            }
            Command::Io(ticket, result) => {
                let key = self.batches.iter().find_map(|(&id, b)| {
                    b.items
                        .iter()
                        .enumerate()
                        .find(|(_, t)| t.io == Some(ticket))
                        .map(|(i, t)| (Key(id, i, t.attempt), b.mine, t.state))
                });
                if let Some((k, mine, state)) = key {
                    if let Some(value) = result {
                        if state == State::Saving {
                            self.saved(k, value)?
                        } else if state == State::Preparing {
                            self.prepared(k, mine)?
                        }
                    } else {
                        self.fail(k, mine, false, "存储空间不足或文件读写失败")?
                    }
                }
            }
        }
        Ok(())
    }
    fn retry(&mut self, id: u64) -> Result<()> {
        if let Some(b) = self.batches.get_mut(&id)
            && b.mine
            && !b.busy()
        {
            for (i, t) in b.items.iter_mut().enumerate() {
                if t.state == State::Failed {
                    self.wire.try_send(Wire::Reset(Key(id, i, t.attempt)))?;
                    t.retries = 0;
                    t.transition(State::Queued);
                    t.bytes = Arc::default();
                    b.dirty = true;
                }
            }
        }
        Ok(())
    }
    fn cancel(&mut self, id: u64, index: Option<usize>) {
        if let Some(b) = self.batches.get_mut(&id) {
            for (i, t) in b.items.iter_mut().enumerate() {
                if index.is_none_or(|n| n == i)
                    && (matches!(t.state, State::Pending | State::Queued)
                        || t.state.active() && t.state != State::Saving)
                {
                    t.dispose(&mut self.events);
                    t.transition(State::Cancelled);
                }
            }
            b.dirty = true;
        }
    }
    fn fail(&mut self, k: Key, mine: bool, temporary: bool, reason: &str) -> Result<()> {
        let Some(t) = task(&mut self.batches, k, mine) else {
            return Ok(());
        };
        if !t.state.active() && t.state != State::Queued {
            return Ok(());
        }
        t.dispose(&mut self.events);
        t.error = reason.to_owned();
        if mine && temporary && t.retries < 2 {
            t.retries += 1;
            t.transition(State::Queued);
            t.bytes = Arc::default();
            self.wire.try_send(Wire::Reset(k))?;
        } else {
            t.transition(State::Failed);
            self.wire.try_send(Wire::Failed(k, temporary && !mine))?;
        }
        Ok(())
    }
    fn saved(&mut self, k: Key, name: String) -> Result<()> {
        if let Some(t) = task(&mut self.batches, k, false)
            && t.state == State::Saving
        {
            t.entry.name = name;
            t.transition(State::Done);
            t.dispose(&mut self.events);
            self.wire
                .try_send(Wire::Saved(k, t.digest.context("missing hash")?))?;
        }
        Ok(())
    }
    fn prepare(&mut self, k: Key, mine: bool) -> Result<()> {
        let b = self.batches.get_mut(&k.0).unwrap();
        b.dirty = true;
        let t = &mut b.items[k.1];
        t.attempt = k.2;
        t.transition(State::Preparing);
        t.digest = None;
        t.ack = None;
        t.bytes = Arc::default();
        if !mine || self.cache.is_some() {
            let root = self.cache.as_ref().unwrap_or(&b.folder);
            let Ok(dir) = tempfile::Builder::new().prefix(".trand-").tempdir_in(root) else {
                return self.fail(k, mine, false, "无法创建缓存");
            };
            let file = dir.path().join("data");
            t.stage = Some(dir);
            if self.cache.is_some() {
                self.serial += 1;
                t.io = Some(self.serial);
                self.events.push(Event::Prepare(
                    self.serial,
                    if mine {
                        t.path.clone()
                    } else {
                        b.folder.clone()
                    },
                    file,
                    t.entry.name.clone(),
                    t.entry.size,
                    mine,
                ));
                return Ok(());
            }
        }
        self.prepared(k, mine)
    }
    fn prepared(&mut self, k: Key, mine: bool) -> Result<()> {
        let Some(t) = task(&mut self.batches, k, mine) else {
            return Ok(());
        };
        t.transition(State::Waiting);
        if mine {
            let path = t
                .stage
                .as_ref()
                .map(|d| d.path().join("data"))
                .unwrap_or_else(|| t.path.clone());
            let Ok(meta) = path.metadata() else {
                return self.fail(k, true, false, "无法读取源文件");
            };
            if !meta.is_file() || t.entry.size.is_some_and(|v| v != meta.len()) {
                return self.fail(k, true, false, "文件大小改变");
            }
            t.entry.size = Some(meta.len());
            self.wire.try_send(Wire::Start(k, meta.len()))?;
        } else {
            self.wire.try_send(Wire::Permit(k))?
        }
        Ok(())
    }
    fn schedule(&mut self) -> Result<()> {
        if self.limit == 0 {
            return Ok(());
        }
        let mut active = 0;
        let mut large = false;
        let mut medium = 0;
        for b in self.batches.values().filter(|b| b.mine) {
            for t in b.items.iter().filter(|t| t.state.active()) {
                active += 1;
                large |= t.large();
                medium += usize::from(t.entry.size.unwrap_or(u64::MAX) > 16 * MIB);
            }
        }
        if active >= self.limit {
            return Ok(());
        }
        let mut queue = Vec::new();
        for (&id, b) in self.batches.iter().filter(|(_, b)| b.mine) {
            for (i, t) in b.items.iter().enumerate() {
                if t.state == State::Queued
                    && (t.retries == 0
                        || t.changed.elapsed() >= Duration::from_millis(500 * t.retries as u64))
                {
                    queue.push((
                        !t.large(),
                        b.created,
                        Key(id, i, t.attempt + 1),
                        t.entry.size.unwrap_or(u64::MAX) > 16 * MIB,
                    ));
                }
            }
        }
        queue.sort_by_key(|v| (v.0, v.1));
        for (small, _, k, mid) in queue {
            if active >= self.limit {
                break;
            }
            if (!small && large) || (mid && medium >= 2) {
                continue;
            }
            active += 1;
            large |= !small;
            medium += usize::from(mid);
            self.prepare(k, true)?;
        }
        Ok(())
    }

    fn remote(&mut self, msg: Wire) -> Result<()> {
        match msg {
            Wire::Offer(id, entries) => {
                if id > i64::MAX as u64
                    || validate(&entries).is_err()
                    || self.batches.contains_key(&id)
                {
                    return Ok(());
                }
                let files = entries
                    .into_iter()
                    .map(|entry| Source {
                        entry,
                        path: PathBuf::new(),
                    })
                    .collect();
                if !self.insert(id, Batch::new(false, files)) {
                    self.wire.try_send(Wire::Cancel(id, None))?
                }
            }
            Wire::Select(id, indices) => {
                if let Some(b) = self.batches.get_mut(&id)
                    && b.mine
                    && b.pending()
                {
                    select(b, indices)
                }
            }
            Wire::Cancel(id, i) => self.cancel(id, i),
            Wire::Retry(id) => self.retry(id)?,
            Wire::Reset(k) => {
                if let Some(t) = task(&mut self.batches, k, false)
                    && matches!(
                        t.state,
                        State::Failed | State::Waiting | State::Transfer | State::Queued
                    )
                {
                    t.dispose(&mut self.events);
                    t.bytes = Arc::default();
                    t.transition(State::Queued);
                }
            }
            Wire::Start(k, size) => {
                if k.2 == 0 || size > i64::MAX as u64 {
                    return Ok(());
                }
                let active = self
                    .batches
                    .values()
                    .filter(|b| !b.mine)
                    .flat_map(|b| &b.items)
                    .filter(|t| t.state.active())
                    .count();
                if let Some(t) = task(&mut self.batches, Key(k.0, k.1, k.2 - 1), false)
                    && t.state == State::Queued
                {
                    t.attempt = k.2;
                    if active >= self.limit || t.entry.size.is_some_and(|s| s != size) {
                        return self.fail(k, false, false, "文件大小或并发异常");
                    }
                    t.entry.size = Some(size);
                    self.prepare(k, false)?;
                }
            }
            Wire::Permit(k) => {
                if let Some(t) = task(&mut self.batches, k, true)
                    && t.state == State::Waiting
                {
                    let path = t
                        .stage
                        .as_ref()
                        .map(|d| d.path().join("data"))
                        .unwrap_or_else(|| t.path.clone());
                    let size = t.entry.size.unwrap();
                    let progress = t.progress();
                    let conn = self.conn.clone();
                    let tx = self.tx.clone();
                    t.transition(State::Transfer);
                    t.handle = Some(self.workers.spawn(async move {
                        let result = async {
                            let file = tokio::fs::File::open(path).await?;
                            let mut stream = timeout(IDLE, conn.open_uni()).await??;
                            stream.write_u64(k.0).await?;
                            stream.write_u32(k.1 as u32).await?;
                            stream.write_u32(k.2).await?;
                            let p = transfer::upload(file, size, &mut stream, progress).await?;
                            stream.finish()?;
                            Ok(*p.digest.as_bytes())
                        }
                        .await;
                        let _ = tx.send(Action::Sent(k, result)).await;
                    }));
                }
            }
            Wire::Saved(k, hash) => {
                if let Some(t) = task(&mut self.batches, k, true)
                    && matches!(t.state, State::Transfer | State::Confirm | State::Cancelled)
                {
                    t.ack = Some(hash);
                    self.confirm(k)?;
                }
            }
            Wire::Failed(k, temp) => {
                let Some(b) = self.batches.get_mut(&k.0) else {
                    return Ok(());
                };
                if b.mine {
                    if let Some(t) = b.items.get(k.1)
                        && t.attempt == k.2
                        && t.state.active()
                    {
                        self.fail(k, true, temp, "对方接收失败")?
                    }
                } else if let Some(t) = b.items.get_mut(k.1)
                    && (t.attempt == k.2 || t.state == State::Queued && t.attempt + 1 == k.2)
                    && (t.state == State::Queued || t.state.active() && t.state != State::Saving)
                {
                    t.attempt = k.2;
                    t.transition(State::Failed);
                    t.error = "发送端读取或传输失败".into();
                    t.dispose(&mut self.events);
                    b.dirty = true;
                }
            }
        }
        Ok(())
    }
    fn confirm(&mut self, k: Key) -> Result<()> {
        if let Some(t) = task(&mut self.batches, k, true)
            && let (Some(hash), Some(ack)) = (t.digest, t.ack)
        {
            if hash != ack {
                return self.fail(k, true, false, "保存回执不匹配");
            }
            t.transition(State::Done);
            t.dispose(&mut self.events)
        }
        Ok(())
    }
    fn action(&mut self, a: Action) -> Result<()> {
        match a {
            Action::Connected(n) => self.limit = n as usize,
            Action::Remote(msg) => self.remote(msg)?,
            Action::Data(k, mut stream) => {
                if let Some(t) = task(&mut self.batches, k, false)
                    && t.state == State::Waiting
                {
                    t.transition(State::Transfer);
                    let progress = t.progress();
                    let size = t.entry.size;
                    let file = t.stage.as_ref().unwrap().path().join("data");
                    let tx = self.tx.clone();
                    t.handle = Some(self.workers.spawn(async move {
                        let result =
                            transfer::download_expected(&mut stream, &file, size, progress)
                                .await
                                .map(|p| *p.digest.as_bytes());
                        let _ = tx.send(Action::Received(k, result)).await;
                    }));
                }
            }
            Action::Sent(k, result) => {
                if let Some(t) = task(&mut self.batches, k, true)
                    && t.state == State::Transfer
                {
                    match result {
                        Ok(hash) => {
                            t.digest = Some(hash);
                            t.transition(State::Confirm);
                            self.confirm(k)?
                        }
                        Err(_) => self.fail(k, true, true, "发送失败")?,
                    }
                }
            }
            Action::Received(k, result) => {
                let Some(b) = self.batches.get_mut(&k.0) else {
                    return Ok(());
                };
                let folder = b.folder.clone();
                if let Some(t) = task(&mut self.batches, k, false)
                    && t.state == State::Transfer
                {
                    let Ok(hash) = result else {
                        return self.fail(k, false, true, "接收或校验失败");
                    };
                    t.digest = Some(hash);
                    t.transition(State::Saving);
                    let file = t.stage.as_ref().unwrap().path().join("data");
                    if let Some(io) = t.io {
                        self.events
                            .push(Event::Save(io, folder, file, t.entry.name.clone()))
                    } else {
                        match save_unique(&folder, &file, &t.entry.name) {
                            Ok(name) => self.saved(k, name)?,
                            Err(_) => self.fail(k, false, false, "保存失败")?,
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
async fn run(
    conn: Connection,
    cache: Option<PathBuf>,
    mut rx: mpsc::Receiver<Command>,
    events: mpsc::Sender<Event>,
    limit: u8,
) -> Result<()> {
    let (tx, mut actions) = mpsc::channel(64);
    let (wire, frames) = mpsc::channel(4096);
    let network = transport(conn.clone(), limit, frames, tx.clone());
    tokio::pin!(network);
    let mut e = Engine {
        conn,
        cache,
        batches: BTreeMap::new(),
        limit: 0,
        wire,
        tx,
        workers: JoinSet::new(),
        events: vec![],
        serial: 0,
    };
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
        r=&mut network=>return r,
        Some(r)=e.workers.join_next()=>{
            // Cancellation belongs to the item. A cancelled worker must never
            // shut down the other batches or the control stream.
            if let Err(error)=r && !error.is_cancelled(){return Err(error.into())}
        }
        Some(a)=actions.recv()=>e.action(a)?,
        Some(cmd)=rx.recv()=>e.command(cmd)?,
        _=tick.tick()=>{
        let mut expired=vec![];
        for(&id,b)in &mut e.batches{
        if b.pending()&&b.created.elapsed()>TTL{expired.push(id)}
        if b.dirty||b.busy(){e.events.push(Event::View(b.view(id)));b.dirty=false;}
        }
        for id in expired{e.command(Command::Cancel(id,None))?}
        }
        }
        e.schedule()?;
        for event in e.events.drain(..) {
            events.send(event).await?
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    async fn peers() -> Result<(Conversation, Conversation)> {
        let ip = Some(Ipv4Addr::LOCALHOST.into());
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::try_join!(
            Conversation::host(ip, |t| {
                tx.send(t.to_owned()).unwrap();
                Ok(())
            }),
            async { Conversation::join(&rx.await?, ip).await }
        )
    }
    async fn view(q: &mut Queue, pred: impl Fn(&View) -> bool) -> View {
        timeout(Duration::from_secs(20), async {
            loop {
                match q.events.recv().await.unwrap() {
                    Event::View(v) if pred(&v) => return v,
                    Event::Notice(s) => panic!("{s}"),
                    _ => (),
                }
            }
        })
        .await
        .unwrap()
    }
    #[tokio::test]
    async fn legacy_chat_and_file() {
        use crate::chat::Incoming;
        let (a, b) = peers().await.unwrap();
        let mut q = Queue::start(&a, None);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("src");
        std::fs::write(&path, b"hello").unwrap();
        q.input
            .send(Command::Send(vec![Source::local(path.clone()).unwrap()]))
            .await
            .unwrap();
        assert!(matches!(q.events.recv().await, Some(Event::Notice(_))));
        let (x, y) = tokio::join!(a.send_text("test"), b.next());
        x.unwrap();
        assert!(matches!(y.unwrap(), Incoming::Text(_)));
        let (x, y) = tokio::join!(b.send_file(&path, |_, _| {}), async {
            let Incoming::File(f) = a.next().await.unwrap() else {
                panic!()
            };
            f.accept(&dir.path().join("copy"), |_, _| {}).await.unwrap()
        });
        assert_eq!(x.unwrap(), Some(y));
    }
    #[tokio::test]
    async fn negotiated_limit_and_retry_budget() -> Result<()> {
        let (a, b) = peers().await?;
        let mut sender = Queue::with_parallelism(&a, None, 3);
        let (control, frames) = mpsc::channel(16);
        let (events, mut actions) = mpsc::channel(16);
        let network = tokio::spawn(transport(b.conn.clone(), 1, frames, events));
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sample");
        std::fs::write(&path, b"test")?;
        assert!(matches!(actions.recv().await, Some(Action::Connected(1))));
        tokio::time::sleep(Duration::from_millis(100)).await;
        sender
            .input
            .send(Command::Send(vec![
                Source::local(path.clone())?,
                Source::local(path)?,
            ]))
            .await?;
        let Some(Action::Remote(Wire::Offer(id, _))) = actions.recv().await else {
            panic!()
        };
        control.send(Wire::Select(id, vec![0, 1])).await?;
        let mut starts = [0; 2];
        timeout(Duration::from_secs(8), async {
            while let Some(action) = actions.recv().await {
                if let Action::Remote(Wire::Start(key, _)) = action {
                    starts[key.1] += 1;
                    assert_eq!(starts[key.1], key.2);
                    assert!(
                        timeout(Duration::from_millis(40), actions.recv())
                            .await
                            .is_err()
                    );
                    control.send(Wire::Failed(key, key.1 == 0)).await.unwrap();
                    if starts == [3, 1] {
                        break;
                    }
                }
            }
        })
        .await?;
        let v = view(&mut sender, |v| v.retry).await;
        assert_eq!(starts, [3, 1]);
        assert!(v.rows.iter().all(|r| r.state.starts_with("失败")));
        network.abort();
        Ok(())
    }
    #[tokio::test]
    async fn cancel_and_retry_only_failed_files() -> Result<()> {
        let (a, b) = peers().await?;
        let (mut s, mut r) = (Queue::start(&a, None), Queue::start(&b, None));
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("original");
        std::fs::write(&input, b"abc")?;
        let out = dir.path().join("dest");
        std::fs::create_dir(&out)?;
        let mut files = Vec::new();
        for _ in 0..6 {
            files.push(Source::local(input.clone())?)
        }
        let missing = dir.path().join("missing");
        files[2].path = missing.clone();
        tokio::time::sleep(Duration::from_millis(350)).await;
        s.input.send(Command::Send(files)).await?;
        let id = view(&mut r, |v| v.offer).await.id;
        r.input
            .send(Command::Accept(id, (0..6).collect(), out.clone()))
            .await?;
        r.input.send(Command::Cancel(id, Some(5))).await?;
        let first = view(&mut s, |b| b.retry).await;
        assert_eq!(first.rows[5].state, "已取消");
        assert_eq!(out.read_dir()?.count(), 4);
        std::fs::write(&missing, b"abc")?;
        r.input.send(Command::Retry(id)).await?;
        let after = view(&mut s, |b| !b.retry && !b.busy).await;
        assert_eq!(after.rows[2].state, "已保存");
        assert_eq!(after.rows[5].state, "已取消");
        assert_eq!(out.read_dir()?.count(), 5);
        Ok(())
    }
    #[tokio::test]
    async fn delayed_provider_receipt_and_cancel() -> Result<()> {
        let (a, b) = peers().await?;
        let cache = tempfile::tempdir()?;
        let (mut s, mut r) = (
            Queue::start(&a, None),
            Queue::start(&b, Some(cache.path().to_owned())),
        );
        let dir = tempfile::tempdir()?;
        let input = dir.path().join("original");
        std::fs::write(&input, b"abc")?;
        tokio::time::sleep(Duration::from_millis(350)).await;
        s.input
            .send(Command::Send(vec![
                Source::local(input.clone())?,
                Source::local(input)?,
            ]))
            .await?;
        let id = view(&mut r, |v| v.offer).await.id;
        r.input
            .send(Command::Accept(id, vec![0, 1], "tree".into()))
            .await?;
        let saved = timeout(Duration::from_secs(5), async {
            loop {
                match r.events.recv().await.unwrap() {
                    Event::Prepare(io, _, _, _, _, _) => r
                        .input
                        .send(Command::Io(io, Some("ok".to_owned())))
                        .await
                        .unwrap(),
                    Event::Save(io, _, _, _) => break io,
                    _ => (),
                }
            }
        })
        .await?;
        let before = view(&mut s, |v| v.percent == 100).await;
        assert!(before.busy && before.rows.iter().all(|r| r.state != "已保存"));
        r.input
            .send(Command::Io(saved, Some("actual".into())))
            .await?;
        view(&mut s, |v| v.rows.iter().any(|r| r.state == "已保存")).await;
        s.input.send(Command::Cancel(id, None)).await?;
        let after = view(&mut s, |v| !v.busy).await;
        assert!(!after.retry);
        assert_eq!(after.rows.iter().filter(|r| r.state == "已取消").count(), 1);
        Ok(())
    }
    #[tokio::test]
    async fn selective_batch() -> Result<()> {
        let (a, b) = peers().await?;
        let (mut s, mut r) = (Queue::start(&a, None), Queue::start(&b, None));
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("same.bin");
        std::fs::write(&path, vec![5; 257000])?;
        let mut files = Vec::new();
        for _ in 0..23 {
            files.push(Source::local(path.clone())?)
        }
        files[3].entry.size = None;
        tokio::time::sleep(Duration::from_millis(400)).await;
        s.input.send(Command::Send(files)).await?;
        let v = view(&mut r, |v| v.offer).await;
        r.input
            .send(Command::Accept(
                v.id,
                (0..20).collect(),
                dir.path().to_owned(),
            ))
            .await?;
        let result = view(&mut s, |v| !v.busy).await;
        assert_eq!(
            result.rows.iter().filter(|t| t.state == "已保存").count(),
            20,
            "{result:?}"
        );
        assert_eq!(result.percent, 100);
        assert_eq!(dir.path().read_dir()?.count(), 21);
        for i in 1..=20 {
            assert_eq!(
                std::fs::read(dir.path().join(format!("same ({i}).bin")))?,
                std::fs::read(&path)?
            )
        }
        Ok(())
    }
}
