package dev.trand.app

import android.app.Application
import android.content.Intent
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.provider.OpenableColumns
import androidx.compose.runtime.*
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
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
internal data class Item(
    val id: Long, val body: String, val status: String = "",
    val file: Boolean = false, val offer: Boolean = false, val busy: Boolean = false
)

internal class ChatModel(app: Application) : AndroidViewModel(app) {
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
    var sharedFile by mutableStateOf<Uri?>(null)
    var saving: Long? by mutableStateOf(null)
    var picking by mutableStateOf(false)
    val items = mutableStateListOf<Item>()

    init {
        check(Bridge.initialize(app) == 1)
        val stale = root.listFiles().orEmpty()
        viewModelScope.launch(Dispatchers.IO) { stale.forEach { it.deleteRecursively() } }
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
        if (op == "start") obj.put("ip", wifiAddress())
        return Bridge.command(obj.toString()) == 1
    }

    fun start(host: Boolean) {
        if (phase != Phase.HOME || (!host && ticket.isBlank())) return
        notice = ""
        phase = Phase.WAIT
        command("start", data = if (host) "" else ticket.trim())
        ticket = ""
        session = viewModelScope.launch {
            while (isActive) {
                for (n in 1..24) {
                    val a = JSONArray(Bridge.poll() ?: break)
                    val id = a.optLong(1)
                    when (a.getString(0)) {
                        "invite" -> invitation = a.getString(1)
                        "connected" -> { invitation = ""; phase = Phase.CHAT }
                        "text" -> append(Item(id, a.getString(2)))
                        "offer" -> append(Item(id, a.getString(2), a.getLong(3).toString() + " 字节", file = true, offer = true))
                        "progress" -> update(id) { it.copy(status = "传输中 " + a.getInt(2) + "%") }
                        "status" -> finish(id, a.getString(2))
                        "save" -> save(id)
                        "end" -> {
                            end(if (phase == Phase.CHAT) "连接已结束，消息已清空" else "连接失败或邀请过期，请检查局域网和邀请")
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
            if (i >= 0) items.removeAt(i)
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
            viewModelScope.launch(Dispatchers.IO) { file.parentFile?.deleteRecursively() }
        }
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
        if (intent.action != Intent.ACTION_SEND) return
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
        append(Item(id, "文件", "读取中", file = true, busy = true))
        viewModelScope.launch(owner) {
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
        outputs[id] = uri
        staging[id] = file
        update(id) { it.copy(offer = false, busy = true, status = "接收中") }
        if (!dir.mkdirs() || !command("accept", id, file.path)) finish(id, "无法接收")
    }

    private fun save(id: Long) {
        val file = staging[id] ?: return
        val uri = outputs[id] ?: return
        val owner = session ?: return
        update(id) { it.copy(status = "正在保存") }
        viewModelScope.launch(owner) {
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
        session?.cancel()
        session = null
        if (phase != Phase.HOME) command("end")
        phase = Phase.HOME
        items.clear()
        outputs.clear()
        staging.values.forEach { it.parentFile?.deleteRecursively() }
        staging.clear()
        draft = ""
        invitation = ""
        ticket = ""
        saving = null
        picking = false
        sharedFile = null
        notice = reason
    }

    override fun onCleared() = end()
}
