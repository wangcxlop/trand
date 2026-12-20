package dev.trand.app

import android.content.ContentResolver
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import kotlinx.coroutines.*
import org.json.JSONObject

/** Only local document handles cross JNI. The peer sees the display name and size. */
internal class BatchStorage(private val resolver: ContentResolver, private val root: File) {
    private val jobs = mutableMapOf<Long, Job>()
    private val reserved = mutableMapOf<Long, Long>()
    private val margin = 32L * 1024 * 1024

    fun source(uri: Uri): JSONObject {
        require(uri.scheme=="content")
        var name = uri.lastPathSegment ?: "文件"
        var size: Long? = null
        resolver.query(uri, null, null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                val n = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                val s = c.getColumnIndex(OpenableColumns.SIZE)
                if (n >= 0 && !c.isNull(n)) name = c.getString(n)
                if (s >= 0 && !c.isNull(s)) size = c.getLong(s).takeIf { it >= 0 }
            }
        }
        name = name.map { if (it in "/\\:" || it.isISOControl()) '_' else it }
            .joinToString("").takeUnless { it.isBlank() || it=="." || it==".." } ?: "文件"
        return JSONObject().put("path",uri.toString()).put("entry",
            JSONObject().put("name",name).put("size",size ?: JSONObject.NULL))
    }

    fun clear() {
        jobs.keys.toList().forEach(::release)
    }

    fun release(id: Long) {
        jobs.remove(id)?.cancel()
        reserved.remove(id)
    }

    fun request(event: JSONObject, scope: CoroutineScope, reply: (Long,String?) -> Unit) {
        val saving = event.has("Save")
        val args = event.getJSONArray(if (saving) "Save" else "Prepare")
        val id = args.getLong(0)
        val uri = Uri.parse(args.getString(1))
        val file = File(args.getString(2))
        jobs[id] = scope.launch {
            val result = try {
                if (saving) withContext(Dispatchers.IO) {
                    save(uri,file,args.getString(3))
                } else {
                    val sending = args.getBoolean(5)
                    val size = args.optLong(4,-1)
                    val needed = if (size<0) margin else Math.multiplyExact(size,if (sending) 1L else 2L)
                    // Bound contention waits, including simultaneous sends in opposite directions.
                    val limit = android.os.SystemClock.elapsedRealtime() + 30000
                    while (needed > root.usableSpace - margin - reserved.values.sum()) {
                        check(reserved.isNotEmpty() && android.os.SystemClock.elapsedRealtime() < limit)
                        delay(250)
                    }
                    reserved[id] = needed
                    if (sending) withContext(Dispatchers.IO) {
                        checkNotNull(resolver.openInputStream(uri)).use { input ->
                            file.outputStream().use { copy(input,it,true) }
                        }
                    }
                    "ok"
                }
            } catch (e: CancellationException) { throw e }
              catch (_: Exception) { null }
            reply(id,result)
        }
    }

    private suspend fun copy(input: InputStream, output: OutputStream, checkSpace: Boolean) {
        val buffer = ByteArray(256*1024)
        var blocks = 0
        while (true) {
            currentCoroutineContext().ensureActive()
            if (checkSpace && blocks++ % 16 == 0) check(root.usableSpace > margin)
            val n = input.read(buffer)
            if (n < 0) break
            output.write(buffer,0,n)
        }
        output.flush()
    }

    // Instrumentation can supply isolated pending MediaStore documents without
    // granting the test runner access to a user's directory.
    internal var createDocument: (Uri, String) -> Uri = { tree, name ->
        val parent = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        checkNotNull(DocumentsContract.createDocument(resolver,parent,"application/octet-stream",name))
    }
    private suspend fun save(tree: Uri, file: File, name: String): String {
        val doc = createDocument(tree,name)
        try {
            file.inputStream().use { input ->
                checkNotNull(resolver.openOutputStream(doc,"w")).use { copy(input,it,false) }
            }
        } catch (e: Exception) {
            runCatching { DocumentsContract.deleteDocument(resolver,doc) }
            throw e
        }
        return runCatching {
            resolver.query(doc,arrayOf(OpenableColumns.DISPLAY_NAME),null,null,null)
                ?.use { if (it.moveToFirst()) it.getString(0) else null }
        }.getOrNull() ?: name
    }
}
