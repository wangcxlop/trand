package dev.trand.app

import android.app.Application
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

/** Opt in with -e peer true and connect chat_probe join using the status ticket.
 * Use a 4096-byte zero fixture on the desktop. Never log raw instrumentation output.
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
            val m = ChatModel(runner.targetContext.applicationContext as Application)
            m.share(Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_TEXT, "你好\n🦀"))
            check(m.draft == "你好\n🦀")
            m.end()
            check(m.draft.isEmpty() && m.items.isEmpty())
        }
    }

    private val large = InstrumentationRegistry.getArguments().getString("large") == "true"

    @Test fun desktopRoundTrip() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("peer") == "true")
        assumeTrue(android.os.Build.VERSION.SDK_INT >= 29)
        val app = runner.targetContext.applicationContext as Application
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
        lateinit var m: ChatModel
        var initialized = false
        try {
            checkNotNull(resolver.openOutputStream(source)).use { out -> repeat(blocks) { out.write(data) } }
            val activity = if (nearby) runner.startActivitySync(
                Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            ) as MainActivity else null
            main {
                m = if (activity != null) {
                    activity.window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                    androidx.lifecycle.ViewModelProvider(activity)[ChatModel::class.java]
                } else ChatModel(app).also { it.start(true) }
                initialized = true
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
