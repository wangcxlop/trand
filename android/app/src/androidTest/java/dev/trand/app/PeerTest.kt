package dev.trand.app

import android.app.ActivityManager
import android.content.ContentValues
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import android.provider.MediaStore
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.util.UUID
import com.google.zxing.*
import com.google.zxing.common.HybridBinarizer
import com.journeyapps.barcodescanner.BarcodeEncoder

/** Opt in with -e peer true and pass the private status ticket to chat_probe on stdin.
 * Profiles idle/text/file/mixed use chat_probe profile IP PROFILE NEW_DESTINATION.
 * Use -e large true for 1 GiB. Never log raw instrumentation output.
 */
@RunWith(AndroidJUnit4::class)
class PeerTest {
    private val runner = InstrumentationRegistry.getInstrumentation()
    private fun main(block: () -> Unit) = runner.runOnMainSync { block() }
    private fun await(condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + if (large) 300000 else 60000
        while (true) {
            var done = false
            main { done = condition() }
            if (done) return
            check(SystemClock.elapsedRealtime() < deadline) { "Peer test timed out" }
            Thread.sleep(40)
        }
    }

    @Test fun shareAndClear() {
        main {
            val m = (runner.targetContext.applicationContext as TrandApp).chat
            m.share(Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_TEXT, "你好\n🦀"))
            check(m.draft == "你好\n🦀")
            m.end()
            check(m.draft.isEmpty() && m.items.isEmpty())
        }
    }

    private val large = InstrumentationRegistry.getArguments().getString("large") == "true"

    @Test fun messageChunksPreserveUnicode() {
        val body = "x".repeat(511) + "🌏\n" + "文字".repeat(4000)
        val parts = messageParts(body)
        check(parts.all { it.length <= 512 && !it.last().isHighSurrogate() })
        check(parts.joinToString("") == body)
    }

    @Test fun desktopRoundTrip() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("peer") == "true")
        assumeTrue(android.os.Build.VERSION.SDK_INT >= 29)
        val app = runner.targetContext.applicationContext as TrandApp
        val args = InstrumentationRegistry.getArguments()
        val profile = args.getString("profile")
        val background = args.getString("background")
        fun sample(stage: String) {
            val info = android.os.Debug.MemoryInfo()
            android.os.Debug.getMemoryInfo(info)
            runner.sendStatus(3, Bundle().apply {
                putString("sample", "$stage pss=" + info.totalPss + " native=" + info.nativePss)
            })
        }
        val resolver = app.contentResolver
        fun document() = checkNotNull(resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI,
            ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, "trand-test-" + UUID.randomUUID() + ".bin")
                put(MediaStore.MediaColumns.IS_PENDING, 1)
            }))
        val source = document()
        val output = document()
        val data = ByteArray(if (large) 1024 * 1024 else 4096)
        val blocks = if (large) 1024 else 1
        val nearby = InstrumentationRegistry.getArguments().getString("nearby") == "true"
        val m = app.chat
        @Suppress("DEPRECATION")
        fun foregroundService(): Boolean =
            app.getSystemService(ActivityManager::class.java)!!.getRunningServices(100)
                .any { it.service.className == TransferService::class.java.name && it.foreground }
        var initialized = false
        try {
            checkNotNull(resolver.openOutputStream(source)).use { out -> repeat(blocks) { out.write(data) } }
            if (profile=="batch") checkNotNull(resolver.openOutputStream(output)).use { it.write(ByteArray(4096)) }
            val activity = if (nearby || profile != null) runner.startActivitySync(
                Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            ) as MainActivity else null
            main {
                if (activity != null) {
                    if (background == null) activity.window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                }
                initialized = true
                if (!nearby) m.start(true)
            }
            if (nearby) {
                await { m.nickname.isNotEmpty() }
                main {
                    check(m.trusted.isEmpty()) { "Use a fresh test profile" }
                    m.pair("show")
                }
            }
            await { m.invitation.isNotEmpty() }
            val ticket = if (nearby) {
                val bitmap = BarcodeEncoder().encodeBitmap(m.invitation, BarcodeFormat.QR_CODE, 768, 768)
                val pixels = IntArray(768 * 768)
                bitmap.getPixels(pixels, 0, 768, 0, 0, 768, 768)
                val image = BinaryBitmap(HybridBinarizer(RGBLuminanceSource(768, 768, pixels)))
                MultiFormatReader().decode(image).text.also { check(it == m.invitation) }
            } else m.invitation
            runner.sendStatus(2, Bundle().apply { putString("pair", ticket) })
            if (nearby) {
                await { m.verify.length == 4 }
                main { m.pair("confirm", true) }
            }
            await { m.phase == Phase.CHAT }
            if (profile == "batch") {
                val received = java.util.concurrent.CopyOnWriteArrayList<android.net.Uri>()
                val original = m.storage.createDocument
                try {
                    main {
                        m.storage.createDocument = { _,_ -> document().also { received.add(it) } }
                    }
                    Thread.sleep(1200)
                    main {
                        val files = arrayListOf(source)
                        repeat(22) { files.add(output) }
                        m.share(Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM,files))
                        check(m.sharedFiles.size==23)
                        m.sendFiles(m.sharedFiles)
                        m.sharedFiles=emptyList()
                    }
                    await {
                        check(m.phase==Phase.CHAT)
                        m.items.any { it.offer && it.batch != null } &&
                            m.items.any { it.batch!=null && it.status.startsWith("已保存 20 ·") }
                    }
                    sample("sent")
                    main {
                        val key=checkNotNull(m.items.first { it.offer }.batch)
                        m.pendingTree = key to (0 until 20).toList()
                        m.tree(MediaStore.Downloads.EXTERNAL_CONTENT_URI)
                    }
                    await {
                        check(m.phase==Phase.CHAT)
                        m.items.count { it.batch!=null && it.status.startsWith("已保存 20 ·") }==2
                    }
                    sample("received")
                    check(received.size==20)
                    val zero=ByteArray(256*1024)
                    val lengths=received.map { uri ->
                        var length=0L
                        checkNotNull(resolver.openInputStream(uri)).use { input ->
                            val buf=ByteArray(256*1024)
                            while (true) {
                                val n=input.read(buf)
                                if(n<0) break
                                check(buf.contentEquals(zero))
                                length+=n
                            }
                        }
                        length
                    }
                    check(lengths.sorted()==List(19){4096L}+data.size.toLong()*blocks)
                    await { check(m.phase==Phase.CHAT);m.items.any { it.body=="done" } }
                    main { m.draft="verified";m.send() }
                    await { m.items.any { it.body=="verified" && it.status=="已送达" } }
                    Thread.sleep(400)
                    return
                } finally {
                    main { m.storage.createDocument = original }
                    received.forEach { resolver.delete(it,null,null) }
                }
            }
            if (profile != null && profile != "duplex") {
                Thread.sleep(1200)
                sample("chat")
                if (profile in listOf("mixed", "text")) {
                    val body = "x".repeat(65535)
                    main { m.draft = "1" + body; m.send() }
                    await { m.items.any { it.body == "1" + body && it.status == "已送达" } &&
                        m.items.any { it.body == "0" + body } }
                }
                repeat(3) { Thread.sleep(1000); sample("display") }
                if (profile !in listOf("idle", "text")) {
                    main { m.sendFile(source) }
                    if (background != null) {
                        runner.sendStatus(4, Bundle().apply { putString("action", background) })
                        if (background == "remove") main { activity!!.finishAndRemoveTask() }
                        await { !activity!!.lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.STARTED) }
                        runner.sendStatus(5, Bundle().apply { putString("state", "stopped") })
                    }
                    val until = SystemClock.elapsedRealtime() + 420000
                    val started = SystemClock.elapsedRealtime()
                    var protected = false
                    while (true) {
                        var status = ""
                        var home = false
                        main {
                            home = m.phase == Phase.HOME
                            status = m.items.lastOrNull()?.status.orEmpty()
                        }
                        if (home && (background == "remove" || profile == "disconnect" || profile == "cancel")) break
                        check(!home) { "Disconnected" }
                        if (!protected && foregroundService()) {
                            protected = true
                            runner.sendStatus(6, Bundle().apply { putString("service", "foreground") })
                        }
                        sample("file")
                        if (profile == "reject" && status == "对方已拒绝") break
                        if (profile == "expire" && status == "发送失败或超时") {
                            check(SystemClock.elapsedRealtime() - started >= 300000)
                            break
                        }
                        if (status == "对方已保存") {
                            check(profile !in listOf("reject", "expire", "disconnect", "cancel"))
                            break
                        }
                        check(status !in listOf("发送失败或超时", "文件读取失败", "对方已拒绝")) { status }
                        check(SystemClock.elapsedRealtime() < until) { "Timed out at $status" }
                        Thread.sleep(1000)
                    }
                    if (large || profile == "expire") check(protected) { "No foreground service observed" }
                    Thread.sleep(1500)
                    check(!foregroundService()) { "Foreground service still running" }
                    main {
                        check(!m.transferring)
                        if (background == "remove") check(m.phase == Phase.HOME && m.items.isEmpty())
                    }
                }
                main { m.end() }
                if (background == null && profile in listOf("idle", "text", "file", "mixed")) {
                    Thread.sleep(30000)
                    sample("closed")
                }
                return
            }
            for (body in listOf("你好 🌏\nhttps://example.org", "fn main() {\n}\n", "x".repeat(65535))) {
                main { m.draft = "1" + body; m.send() }
                await { m.items.any { it.body == "1" + body && it.status == "已送达" } &&
                        m.items.any { it.body == "0" + body } }
            }
            main {
                m.share(Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, source))
                m.sendFile(m.sharedFile)
            }
            await {
                check(m.phase == Phase.CHAT) { "Disconnected during upload" }
                m.items.any { it.offer } && m.items.any { it.status == "对方已保存" }
            }
            main { m.respond(m.items.first { it.offer }.id, output) }
            if (background != null && activity != null) {
                runner.sendStatus(4, Bundle().apply { putString("action", background) })
                await { !activity.lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.STARTED) }
                runner.sendStatus(5, Bundle().apply { putString("state", "stopped") })
            }
            await { m.phase == Phase.HOME }
            main { check(m.items.isEmpty() && m.draft.isEmpty() && m.sharedFile == null) }
            if (nearby) {
                await { m.trusted.size == 1 }
                await { m.phase == Phase.CHAT }
                await { m.phase == Phase.HOME }
                main { m.pair("forget", 0) }
                await { m.trusted.isEmpty() }
            }
            checkNotNull(resolver.openInputStream(output)).use { input ->
                val buf = ByteArray(data.size)
                repeat(blocks) {
                    java.io.DataInputStream(input).readFully(buf)
                    check(buf.contentEquals(data))
                }
                check(input.read() == -1)
            }
        } finally {
            if (initialized) main { m.visible(false); m.end() }
            resolver.delete(source, null, null)
            resolver.delete(output, null, null)
        }
    }
}
