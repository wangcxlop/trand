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

/** Opt in with -e peer true and connect chat_probe join using the status ticket.
 * Use a 4096-byte zero fixture on the desktop. Never log raw instrumentation output.
 */
@RunWith(AndroidJUnit4::class)
class PeerTest {
    private val runner = InstrumentationRegistry.getInstrumentation()
    private fun main(block: () -> Unit) = runner.runOnMainSync { block() }
    private fun await(condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 60000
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
        val data = ByteArray(4096)
        lateinit var m: ChatModel
        try {
            checkNotNull(resolver.openOutputStream(source)).use { it.write(data) }
            main {
                m = ChatModel(app)
                m.start(true)
            }
            await { m.invitation.isNotEmpty() }
            runner.sendStatus(2, Bundle().apply { putString("pair", m.invitation) })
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
            await { m.items.any { it.offer } && m.items.any { it.status == "对方已保存" } }
            main { m.respond(m.items.first { it.offer }.id, output) }
            await { m.phase == Phase.HOME }
            main { check(m.items.isEmpty() && m.draft.isEmpty() && m.sharedFile == null) }
            checkNotNull(resolver.openInputStream(output)).use {
                check(it.readBytes().contentEquals(data))
            }
        } finally {
            main { m.end() }
            resolver.delete(source, null, null)
            resolver.delete(output, null, null)
        }
    }
}
