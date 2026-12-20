//! All Java calls are short, main-thread operations. Per-session queues isolate
//! late results from a new peer. Only the worker owns QUIC streams and offers.
use jni::{
    JNIEnv,
    objects::{JObject, JString},
    sys::{jint, jstring},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::{
    runtime::Runtime,
    sync::{mpsc, oneshot},
    task::JoinSet,
};
use trand_core::chat::{Conversation, Incoming};
use trand_core::nearby;

#[cfg(target_os = "android")]
static APP: std::sync::OnceLock<(jni::JavaVM, jni::objects::GlobalRef)> =
    std::sync::OnceLock::new();

struct Vault;
#[cfg(target_os = "android")]
impl nearby::Vault for Vault {
    fn load(&self) -> anyhow::Result<Option<Vec<u8>>> {
        let (vm, app) = APP.get().ok_or_else(|| anyhow::anyhow!("no application"))?;
        let mut env = vm.attach_current_thread()?;
        let bytes = env
            .call_method(app.as_obj(), "loadVault", "()[B", &[])?
            .l()?;
        anyhow::ensure!(!bytes.is_null(), "keystore unavailable");
        let data = env.convert_byte_array(jni::objects::JByteArray::from(bytes))?;
        Ok((!data.is_empty()).then_some(data))
    }
    fn save(&self, bytes: &[u8]) -> anyhow::Result<()> {
        let (vm, app) = APP.get().ok_or_else(|| anyhow::anyhow!("no application"))?;
        let mut env = vm.attach_current_thread()?;
        let data = env.byte_array_from_slice(bytes)?;
        anyhow::ensure!(
            env.call_method(
                app.as_obj(),
                "saveVault",
                "([B)Z",
                &[jni::objects::JValue::Object(&data)]
            )?
            .z()?,
            "keystore write failed"
        );
        Ok(())
    }
}
#[cfg(not(target_os = "android"))]
impl nearby::Vault for Vault {
    fn load(&self) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn save(&self, _: &[u8]) -> anyhow::Result<()> {
        anyhow::bail!("Android required")
    }
}

static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| Runtime::new().expect("runtime"));
static ACTIVE: Mutex<Option<Session>> = Mutex::new(None);

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_trand_app_Bridge_initialize(
    env: JNIEnv,
    _obj: JObject,
    app: JObject,
) -> jint {
    let (Ok(vm), Ok(app)) = (env.get_java_vm(), env.new_global_ref(app)) else {
        return 0;
    };
    APP.get_or_init(|| {
        // SAFETY: this library is loaded once per process. The global reference
        // keeps the application (never an Activity) alive for the VM lifetime.
        unsafe {
            ndk_context::initialize_android_context(
                vm.get_java_vm_pointer().cast(),
                app.as_obj().as_raw().cast(),
            );
        }
        (vm, app)
    });
    1
}
struct Session {
    input: mpsc::Sender<Value>,
    events: mpsc::Receiver<Value>,
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_trand_app_Bridge_command(
    mut env: JNIEnv,
    _obj: JObject,
    raw: JString,
) -> jint {
    let Ok(s) = env.get_string(&raw) else {
        return 0;
    };
    let Ok(msg) = serde_json::from_str::<Value>(&String::from(s)) else {
        return 0;
    };
    let Ok(mut active) = ACTIVE.lock() else {
        return 0;
    };
    match msg["op"].as_str() {
        Some("end") => *active = None,
        Some("start" | "near") => {
            let (input, rx) = mpsc::channel(32);
            let (tx, events) = mpsc::channel(64);
            RUNTIME.spawn(async move {
                let _ = session(msg, rx, &tx).await;
                let _ = tx.send(json!(["end"])).await;
            });
            *active = Some(Session { input, events });
        }
        _ => {
            return i32::from(
                active
                    .as_ref()
                    .is_some_and(|s| s.input.try_send(msg).is_ok()),
            );
        }
    }
    1
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_trand_app_Bridge_poll(env: JNIEnv, _obj: JObject) -> jstring {
    let event = ACTIVE
        .lock()
        .ok()
        .and_then(|mut a| a.as_mut()?.events.try_recv().ok());
    event
        .and_then(|v| env.new_string(v.to_string()).ok())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

fn progress(id: i64, events: &mpsc::Sender<Value>) -> impl FnMut(u64, u64) + '_ {
    let mut last = 0;
    move |done, total| {
        let percent = done.saturating_mul(100) / total.max(1);
        if percent > last {
            last = percent;
            let _ = events.try_send(json!(["progress", id, percent, done]));
        }
    }
}

async fn session(
    start: Value,
    mut rx: mpsc::Receiver<Value>,
    tx: &mpsc::Sender<Value>,
) -> anyhow::Result<()> {
    // Replacing ACTIVE drops the event receiver. Stop pending work immediately,
    // but let the endpoint flush CONNECTION_CLOSE before releasing its socket.
    let cache = start["cache"].as_str().map(std::path::PathBuf::from);
    let c = tokio::select! {
        _ = tx.closed() => return Ok(()),
        result = connect(start, &mut rx, tx) => Arc::new(result?),
    };
    let result = tokio::select! {
        biased;
        _ = tx.closed() => Ok(()),
        result = connected(c.clone(), rx, tx,cache) => result,
    };
    c.close().await;
    result
}

async fn connect(
    start: Value,
    rx: &mut mpsc::Receiver<Value>,
    tx: &mpsc::Sender<Value>,
) -> anyhow::Result<Conversation> {
    let ip = start["ip"].as_str().and_then(|s| s.parse().ok());
    let ticket = start["data"].as_str().unwrap_or_default();
    let c = if start["op"] == "near" {
        let (send, actions) = mpsc::channel(16);
        let lobby = nearby::run(ip, Arc::new(Vault), actions, |event| {
            let _ = tx.try_send(json!(["near", event]));
        });
        tokio::pin!(lobby);
        loop {
            tokio::select! {
                result=&mut lobby=>break result?,
                Some(value)=rx.recv()=>{
                    if let Ok(action)=serde_json::from_value(value){
                        send.try_send(action).map_err(|_|anyhow::anyhow!("queue full"))?;
                    }
                }
            }
        }
    } else if ticket.is_empty() {
        Conversation::host(ip, |t| {
            tx.try_send(json!(["invite", t]))?;
            Ok(())
        })
        .await?
    } else {
        Conversation::join(ticket, ip).await?
    };
    Ok(c)
}

async fn connected(
    c: Arc<Conversation>,
    mut rx: mpsc::Receiver<Value>,
    tx: &mpsc::Sender<Value>,
    cache: Option<std::path::PathBuf>,
) -> anyhow::Result<()> {
    tx.send(json!(["connected"])).await?;
    let mut tasks = JoinSet::new();
    let mut batch = cache.map(|path| trand_core::batch::Queue::start(&c, Some(path)));
    let mut offers = HashMap::new();
    let mut saves: HashMap<i64, oneshot::Sender<bool>> = HashMap::new();
    let mut serial = 0i64;
    let mut clock = tokio::time::interval(Duration::from_secs(1));
    // Keep the receive future alive across command/clock events: cancelling a
    // partially read QUIC stream would lose the message.
    let mut next = Box::pin(c.next());
    loop {
        tokio::select! {
            Some(event)=async{match batch.as_mut(){Some(q)=>q.events.recv().await,None=>std::future::pending().await}}=>{
                tx.send(json!(["batch",event])).await?;
            }
            result=&mut next=>{
                next=Box::pin(c.next());
                serial-=1;
                match result? {
                    Incoming::Text(t)=>tx.send(json!(["text",serial,t])).await?,
                    Incoming::File(f)=>{
                        if offers.len()>=8 {f.decline().await?;continue}
                        tx.send(json!(["offer",serial,f.name(),f.bytes()])).await?;
                        offers.insert(serial,f);
                    }
                }
            }
            _=clock.tick()=>{
                let expired:Vec<_>=offers.iter().filter(|(_,f)|f.expired()).map(|(&id,_)|id).collect();
                for id in expired {
                    offers.remove(&id);
                    tx.send(json!(["status",id,"已过期"])).await?;
                }
                saves.retain(|_,s|!s.is_closed());
            }
            Some(done)=tasks.join_next()=>{done?;}
            Some(cmd)=rx.recv()=>{
                let id=cmd["id"].as_i64().unwrap_or_default();
                let data=cmd["data"].as_str().unwrap_or_default().to_owned();
                let tx=tx.clone();
                let peer=c.clone();
                match cmd["op"].as_str(){
                    Some("batch")=>{
                        if let Some(q)=batch.as_ref()&&let Ok(command)=serde_json::from_str(&data){
                            if q.input.try_send(command).is_err(){tx.send(json!(["batch",{"Notice":"队列暂不可用"}])).await?;}
                        }else{tx.send(json!(["batch",{"Notice":"批量参数无效"}])).await?;}
                    }
                    Some("text")=>{tasks.spawn(async move{
                        let status=if peer.send_text(&data).await.is_ok(){"已送达"}else{"未确认"};
                        let _=tx.send(json!(["status",id,status])).await;
                    });}
                    Some("file")=>{tasks.spawn(async move{
                        let status=match peer.send_file(data.as_ref(),progress(id,&tx)).await {
                            Ok(Some(_))=>"对方已保存",Ok(None)=>"对方已拒绝",Err(_)=>"发送失败或超时",
                        };
                        let _=tx.send(json!(["status",id,status])).await;
                    });}
                    Some("decline")=>{
                        if let Some(f)=offers.remove(&id){
                            tasks.spawn(async move{let _=f.decline().await;});
                        }
                    }
                    Some("accept")=>{
                        let Some(f)=offers.remove(&id) else {tx.send(json!(["status",id,"已过期"])).await?;continue};
                        let (confirm,saved)=oneshot::channel();
                        saves.insert(id,confirm);
                        tasks.spawn(async move{
                            let save=async{
                                tx.send(json!(["save",id])).await?;
                                anyhow::ensure!(saved.await?,"save failed");
                                Ok(())
                            };
                            let ok=f.accept_with_save(data.as_ref(),progress(id,&tx),save).await.is_ok();
                            let status=if ok{"已校验并保存"}else{"接收或确认失败"};
                            let _=tx.send(json!(["status",id,status])).await;
                        });
                    }
                    Some("saved")=>{if let Some(s)=saves.remove(&id){let _=s.send(data=="ok");}}
                    _=>{}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ending_android_session_closes_idle_peer_promptly() {
        tokio::time::timeout(Duration::from_secs(8), async {
            let (_cmd, rx) = mpsc::channel(8);
            let (tx, mut events) = mpsc::channel(8);
            let worker =
                tokio::spawn(async move { session(json!({"ip":"127.0.0.1"}), rx, &tx).await });
            let invite = events.recv().await.unwrap();
            let peer = Conversation::join(
                invite[1].as_str().unwrap(),
                Some(std::net::Ipv4Addr::LOCALHOST.into()),
            )
            .await
            .unwrap();
            assert_eq!(events.recv().await.unwrap(), json!(["connected"]));
            drop(events);
            assert!(peer.next().await.is_err());
            worker.await.unwrap().unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn bridge_exchanges_unicode_and_acknowledges_before_disconnect() {
        tokio::time::timeout(Duration::from_secs(10), async {
            let (cmd, rx) = mpsc::channel(8);
            let (tx, mut events) = mpsc::channel(8);
            let worker =
                tokio::spawn(async move { session(json!({"ip":"127.0.0.1"}), rx, &tx).await });
            let invite = events.recv().await.unwrap();
            assert_eq!(invite[0], "invite");
            let desktop = Conversation::join(
                invite[1].as_str().unwrap(),
                Some(std::net::Ipv4Addr::LOCALHOST.into()),
            )
            .await
            .unwrap();
            assert_eq!(events.recv().await.unwrap(), json!(["connected"]));
            cmd.send(json!({"op":"text","id":1,"data":"你好\n🌏"}))
                .await
                .unwrap();
            assert!(matches!(desktop.next().await.unwrap(), Incoming::Text(t) if t=="你好\n🌏"));
            assert_eq!(events.recv().await.unwrap(), json!(["status", 1, "已送达"]));
            desktop.send_text("收到").await.unwrap();
            assert_eq!(events.recv().await.unwrap(), json!(["text", -1, "收到"]));
            desktop.close().await;
            assert!(worker.await.unwrap().is_err());
            assert!(events.recv().await.is_none());
        })
        .await
        .unwrap();
    }
}
