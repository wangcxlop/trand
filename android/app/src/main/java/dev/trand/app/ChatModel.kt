package dev.trand.app

import android.app.Application
import android.content.Intent
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.provider.OpenableColumns
import androidx.compose.runtime.*
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.Inet4Address
import java.util.UUID

internal object Bridge {
    init { System.loadLibrary("trand_android") }
    external fun initialize(app: Application): Int
    external fun command(raw: String): Int
    external fun poll(): String?
}

internal enum class Phase { HOME, WAIT, CHAT }
internal data class Device(val id:String, val name:String, val platform:String)
internal data class Item(
    val id: Long, val body: String, val status: String = "",
    val file: Boolean = false, val offer: Boolean = false, val busy: Boolean = false,
    val percent: Int = -1, val bytes: Long = 0, val batch:Long? = null
)

internal class ChatModel(private val app: Application) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var exitWhenIdle = false
    fun activeFiles() = items.filter { it.file && it.busy }
    val transferring get() = items.any { it.file && it.busy }

    fun taskRemoved() {
        visible = false
        if (transferring) exitWhenIdle = true else end()
    }

    private fun startTransfer() {
        if (transferring) return
        try {
            app.startForegroundService(Intent(app, TransferService::class.java))
        } catch (_: RuntimeException) {
            notice = "无法启动后台传输，请保持 Trand 在前台"
        }
    }

    private val resolver = app.contentResolver
    private val root = File(app.cacheDir, "transfers")
    private val networks = app.getSystemService(ConnectivityManager::class.java)!!
    private var session: Job? = null
    private var serial = 0L
    private val staging = mutableMapOf<Long, File>()
    private val outputs = mutableMapOf<Long, Uri>()
    var phase by mutableStateOf(Phase.HOME)
        private set
    var ticket by mutableStateOf("")
    var invitation by mutableStateOf("")
    var draft by mutableStateOf("")
    var notice by mutableStateOf("")

    val batches = mutableStateMapOf<Long, JSONObject>()
    var panel by mutableStateOf<Long?>(null)
    var pendingTree: Pair<Long,List<Int>>? = null
    private val ids = mutableMapOf<Long, Long>()
    internal val storage = BatchStorage(resolver, root)
    fun batch(op:String, value:Any):Boolean {
        val sent = command("batch",data = JSONObject().put(op,value).toString())
        if (!sent) notice = "队列忙，请重试"
        return sent
    }

    fun sendFiles(uris:List<Uri>) {
        if (uris.isEmpty() || phase != Phase.CHAT) return
        if (uris.size == 1) { sendFile(uris.first()); return }
        if (uris.size > 1024) { notice = "每批最多 1024 个文件"; return }
        val owner = session ?: return
        scope.launch(owner) {
            try {
                notice = "正在读取文件清单…"
                val files = withContext(Dispatchers.IO) {
                    JSONArray().apply { uris.forEach { put(storage.source(it)) } }
                }
                notice = ""
                batch("Send",files)
            } catch (e: CancellationException) { throw e }
              catch (_: Exception) { notice = "无法读取文件清单" }
        }
    }

    fun tree(uri: Uri?) {
        val (id,indices) = pendingTree ?: return
        pendingTree = null
        if (uri != null && batches[id]?.optBoolean("offer")==true) {
            batch("Accept",JSONArray().put(id).put(JSONArray(indices)).put(uri.toString()))
        }
    }

    private fun batchEvent(event:JSONObject) {
        when {
            event.has("Notice") -> notice = event.getString("Notice")
            event.has("View") -> {
                val view = event.getJSONObject("View")
                val key = view.getLong("id")
                val mine = view.getBoolean("mine")
                val id = ids.getOrPut(key) { if (mine) ++serial else -(Long.MAX_VALUE - ++serial) }
                val busy = view.getBoolean("busy")
                val title = (if (mine) "发送" else "接收") + " · " + view.getJSONArray("rows").length() + " 个文件"
                val item = Item(id,title,view.getString("summary"),file=true,busy=busy,
                    offer=view.getBoolean("offer"),percent=view.getInt("percent"),batch=key)
                if (busy) startTransfer()
                if (items.none { it.id==id }) append(item) else update(id) { item }
                batches[key]=view
                if (exitWhenIdle && !transferring) end()
            }
            event.has("Release") -> storage.release(event.getLong("Release"))
            else -> {
                val owner = session ?: return
                storage.request(event, CoroutineScope(owner+Dispatchers.Main.immediate)) { ticket, result ->
                    batch("Io",JSONArray().put(ticket).put(result ?: JSONObject.NULL))
                }
            }
        }
    }

    var sharedFiles by mutableStateOf(emptyList<Uri>())
    var sharedFile by mutableStateOf<Uri?>(null)
    var saving: Long? by mutableStateOf(null)
    var picking by mutableStateOf(false)
    val items = mutableStateListOf<Item>()
    var devices by mutableStateOf(emptyList<Device>())
    var nickname by mutableStateOf("")
    var trusted by mutableStateOf(emptyList<String>())
    var verify by mutableStateOf("")
    var peer by mutableStateOf("")
    var waiting by mutableStateOf("")
    private var visible = false
    private val multicast = app.getSystemService(android.net.wifi.WifiManager::class.java)
        ?.createMulticastLock("Trand nearby")?.apply { setReferenceCounted(false) }

    fun visible(value:Boolean) {
        visible = value
        if (phase != Phase.HOME) return
        if (value) discover() else stopDiscovery()
    }

    private fun stopDiscovery() {
        session?.cancel()
        session = null
        command("end")
        devices = emptyList()
        if (multicast?.isHeld == true) multicast.release()
    }

    private fun discover() {
        if (session != null) return
        runCatching { multicast?.acquire() }
        command("near")
        poll()
    }

    fun pair(action:String, value:Any? = null) {
        if (phase == Phase.HOME) discover()
        if (action == "scan" && !(value as? String).orEmpty().startsWith("trand-pair1-")) {
            notice = "请扫描 Trand 配对二维码"
            return
        }
        val data = JSONObject().put("op","pair").put("action",action).put("value",value)
        if (Bridge.command(data.toString()) == 0) { notice = "操作失败，请重试"; return }
        notice = ""
        if (action in listOf("scan","show","dial","confirm")) {
            phase = Phase.WAIT
            ticket = ""
            verify = ""
            waiting = "正在连接…"
        }
    }

    private fun state(event:JSONObject) {
        when (event.getString("kind")) {
            "devices" -> {
                val peers = event.getJSONArray("peers")
                devices = List(peers.length()) { i ->
                    val d = peers.getJSONObject(i)
                    Device(d.getString("id"),d.getString("name"),d.getString("platform"))
                }
            }
            "profile" -> {
                nickname = event.getString("name")
                val list = event.getJSONArray("trusted")
                trusted = List(list.length()) { list.getString(it) }
            }
            "qr" -> invitation = event.getString("ticket")
            "connecting" -> waiting = if(event.getBoolean("reverse")) "正在尝试反向连接…" else "正在连接…"
            "verify" -> {
                invitation = ""
                phase = Phase.WAIT
                peer = event.getString("name")
                verify = event.getString("code")
            }
            "waiting" -> waiting = "等待对方确认…"
            "warning" -> notice = event.getString("message")
        }
    }

    init {
        check(Bridge.initialize(app) == 1)
        val stale = root.listFiles().orEmpty()
        scope.launch(Dispatchers.IO) { stale.forEach { it.deleteRecursively() } }
    }

    @Suppress("DEPRECATION")
    private fun wifiAddress(): String? {
        val wifi = networks.allNetworks.firstOrNull {
            networks.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true
        } ?: return null
        return networks.getLinkProperties(wifi)?.linkAddresses?.map { it.address }
            ?.firstOrNull { it is Inet4Address && it.isSiteLocalAddress }?.hostAddress
    }

    private fun command(op: String, id: Long = 0, data: String = ""): Boolean {
        val obj = JSONObject().put("op", op).put("id", id).put("data", data)
        if (op == "start" || op == "near") { root.mkdirs(); obj.put("ip", wifiAddress()).put("cache",root.path) }
        return Bridge.command(obj.toString()) == 1
    }

    fun start(host: Boolean) {
        if (phase != Phase.HOME || (!host && ticket.isBlank())) return
        if (!host && ticket.trim().startsWith("trand-pair1-")) {
            pair("scan",ticket.trim())
            return
        }
        stopDiscovery()
        notice = ""
        phase = Phase.WAIT
        command("start", data = if (host) "" else ticket.trim())
        ticket = ""
        poll()
    }

    private fun poll() {
        session = scope.launch {
            while (isActive) {
                for (n in 1..24) {
                    ensureActive()
                    val a = JSONArray(Bridge.poll() ?: break)
                    val id = a.optLong(1)
                    when (a.getString(0)) {
                        "batch" -> batchEvent(a.getJSONObject(1))
                        "near" -> state(a.getJSONObject(1))
                        "invite" -> invitation = a.getString(1)
                        "connected" -> {
                            invitation = ""; verify = ""; phase = Phase.CHAT
                            if (multicast?.isHeld == true) multicast.release()
                        }
                        "text" -> append(Item(id, a.getString(2)))
                        "offer" -> append(Item(id, a.getString(2), a.getLong(3).toString() + " 字节", file = true, offer = true))
                        "progress" -> update(id) { it.copy(status = "传输中 " + a.getInt(2) + "%", percent = a.getInt(2), bytes = a.optLong(3)) }
                        "status" -> finish(id, a.getString(2))
                        "save" -> save(id)
                        "end" -> {
                            if (phase == Phase.HOME) {
                                stopDiscovery()
                                notice = "附近发现不可用，请检查网络并重试"
                            } else end(if (phase == Phase.CHAT) "连接已结束，消息已清空" else "连接失败或邀请过期，请交换出码方或检查网络隔离")
                            return@launch
                        }
                    }
                }
                delay(60)
            }
        }
    }

    private fun append(item: Item) {
        if (items.size >= 200) {
            val i = items.indexOfFirst { !it.busy && !it.offer }
            if (i >= 0) items.removeAt(i).batch?.let { batches.remove(it); ids.remove(it) }
        }
        items.add(item)
    }

    private fun update(id: Long, change: (Item) -> Item) {
        val i = items.indexOfFirst { it.id == id }
        if (i >= 0) items[i] = change(items[i])
    }

    private fun finish(id: Long, status: String) {
        update(id) { it.copy(status = status, busy = false, offer = false) }
        outputs.remove(id)
        staging.remove(id)?.let { file ->
            scope.launch(Dispatchers.IO) { file.parentFile?.deleteRecursively() }
        }
        if (exitWhenIdle && !transferring) end()
    }

    fun send() {
        if (phase != Phase.CHAT || draft.isBlank() || draft.toByteArray().size > 65536) return
        val id = ++serial
        if (command("text", id, draft)) {
            append(Item(id, draft, "发送中", busy = true))
            draft = ""
        }
    }

    @Suppress("DEPRECATION")
    fun share(intent: Intent) {
        if (intent.action == Intent.ACTION_SEND_MULTIPLE) {
            sharedFile = null
            sharedFiles = intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty().filter { it.scheme=="content" }
            return
        }
        if (intent.action != Intent.ACTION_SEND) return
        sharedFiles = emptyList()
        val uri = intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
        val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()
        when {
            uri?.scheme == "content" -> sharedFile = uri
            !text.isNullOrBlank() && text.toByteArray().size <= 65536 -> draft = text
            else -> notice = "请分享单个文件或不超过 64 KiB 的文字"
        }
    }

    fun sendFile(uri: Uri?) {
        if (uri?.scheme != "content" || phase != Phase.CHAT) return
        val owner = session ?: return
        val id = ++serial
        val dir = File(root, UUID.randomUUID().toString())
        startTransfer()
        append(Item(id, "文件", "读取中", file = true, busy = true))
        scope.launch(owner) {
            try {
                val file = withContext(Dispatchers.IO) {
                    val raw = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                        ?.use { if (it.moveToFirst()) it.getString(0) else null } ?: "文件"
                    val name = raw.map { if (it in "/\\:" || it.isISOControl()) '_' else it }
                        .joinToString("").takeUnless { it.isBlank() || it == "." || it == ".." } ?: "文件"
                    check(dir.mkdirs())
                    File(dir, name).also { target ->
                        checkNotNull(resolver.openInputStream(uri)).use { input ->
                            target.outputStream().use { output -> stream(input, output) }
                        }
                    }
                }
                staging[id] = file
                update(id) { it.copy(body = file.name, status = "等待接收") }
                check(command("file", id, file.path))
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                finish(id, "文件读取失败")
            } finally {
                if (id !in staging) withContext(NonCancellable + Dispatchers.IO) { dir.deleteRecursively() }
            }
        }
    }

    private suspend fun stream(input: java.io.InputStream, output: java.io.OutputStream) {
        val buf = ByteArray(256 * 1024)
        while (true) {
            currentCoroutineContext().ensureActive()
            val n = input.read(buf)
            if (n < 0) break
            output.write(buf, 0, n)
        }
        output.flush()
    }

    fun respond(id: Long, uri: Uri?) {
        if (items.none { it.id == id && it.offer }) return
        if (uri?.scheme != "content") {
            command("decline", id)
            finish(id, "已拒绝")
            return
        }
        val dir = File(root, UUID.randomUUID().toString())
        val file = File(dir, "verified")
        startTransfer()
        outputs[id] = uri
        staging[id] = file
        update(id) { it.copy(offer = false, busy = true, status = "接收中") }
        if (!dir.mkdirs() || !command("accept", id, file.path)) finish(id, "无法接收")
    }

    private fun save(id: Long) {
        val file = staging[id] ?: return
        val uri = outputs[id] ?: return
        val owner = session ?: return
        update(id) { it.copy(status = "正在保存", percent = -1) }
        scope.launch(owner) {
            val success = try {
                withContext(Dispatchers.IO) {
                    file.inputStream().use { input ->
                        checkNotNull(resolver.openOutputStream(uri, "wt")).use { output -> stream(input, output) }
                    }
                }
                true
            } catch (e: CancellationException) { throw e }
              catch (_: Exception) { false }
            command("saved", id, if (success) "ok" else "error")
        }
    }

    fun end(reason: String = "会话已清空") {
        stopDiscovery()
        verify = ""
        peer = ""
        waiting = ""
        phase = Phase.HOME
        storage.clear()
        panel = null
        pendingTree = null
        batches.clear()
        ids.clear()
        sharedFiles = emptyList()
        items.clear()
        outputs.clear()
        val stale = staging.values.toList()
        scope.launch(Dispatchers.IO) { stale.forEach { it.parentFile?.deleteRecursively() } }
        exitWhenIdle = false
        staging.clear()
        draft = ""
        invitation = ""
        ticket = ""
        saving = null
        picking = false
        sharedFile = null
        notice = reason
        if (visible) discover()
    }


}
