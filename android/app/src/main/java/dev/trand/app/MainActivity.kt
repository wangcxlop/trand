package dev.trand.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.Image
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.FilterQuality
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeEncoder
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions

class MainActivity : ComponentActivity() {
    private val model get() = (application as TrandApp).chat

    override fun onDestroy() {
        if (isFinishing && !isChangingConfigurations) model.taskRemoved()
        super.onDestroy()
    }

    override fun onStart() { super.onStart(); model.visible(true) }
    override fun onStop() { model.visible(false); super.onStop() }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        if (savedInstanceState == null) model.share(intent)
        setIntent(Intent())
        setContent { Trand(model) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        model.share(intent)
    }
}

private val teal = Color(0xff006c67)
private val mint = Color(0xffd5f5eb)
private val ink = Color(0xff162c3d)
private val muted = Color(0xff516979)
private val full = Modifier.fillMaxWidth()

@Composable
private fun Trand(m: ChatModel) {
    val clipboard = LocalContext.current.getSystemService(ClipboardManager::class.java)
    val copy: (String) -> Unit = { clipboard?.setPrimaryClip(ClipData.newPlainText("Trand", it)) }
    val scan = rememberLauncherForActivityResult(ScanContract()) { result ->
        result.contents?.let { m.pair("scan", it) }
            ?: run { m.notice = "未完成扫描，可点选设备或粘贴邀请" }
    }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) {
        if (m.picking) m.sendFiles(it)
        m.picking = false
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        m.saving?.let { m.respond(it, uri) }
        m.saving = null
    }
    val activity = LocalContext.current as MainActivity
    var confirmEnd by remember(m.phase, m.transferring) { mutableStateOf(false) }
    var notificationsAllowed by remember {
        mutableStateOf(activity.getSystemService(android.app.NotificationManager::class.java)!!.areNotificationsEnabled())
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        notificationsAllowed = it
    }
    BackHandler(m.phase != Phase.HOME) {
        if (m.transferring) activity.moveTaskToBack(true) else m.end()
    }
    MaterialTheme(colorScheme = lightColorScheme(primary = teal, onSurface = ink, surface = Color.White)) {
        if (confirmEnd) {
            AlertDialog(
                onDismissRequest = { confirmEnd = false },
                title = { Text("仍有文件未传完") },
                text = { Text("取消后，未完成的文件需要重新发送。退出会清空本次聊天。") },
                confirmButton = { TextButton({ confirmEnd = false }) { Text("继续传输") } },
                dismissButton = { TextButton({ confirmEnd = false; m.end() }) { Text("取消传输并退出") } }
            )
        }
        Column(Modifier.fillMaxSize().background(Color(0xfff2f6f9)).safeDrawingPadding().imePadding().padding(18.dp)) {
            Row(full, verticalAlignment = Alignment.CenterVertically) {
                Surface(shape = RoundedCornerShape(12.dp), color = teal) {
                    Text("⇄", Modifier.padding(horizontal = 9.dp, vertical = 3.dp), fontSize = 24.sp, color = Color.White)
                }
                Text("Trand", Modifier.padding(start = 10.dp).weight(1f), color = ink, fontSize = 25.sp, fontWeight = FontWeight.Bold)
                if (m.phase == Phase.HOME) Text("局域网直连", color = teal)
                else TextButton({ if (m.transferring) confirmEnd = true else m.end() }) { Text("结束会话") }
            }
            Spacer(Modifier.height(14.dp))
            if (m.notice.isNotEmpty()) Text(m.notice, color = teal)
            if (m.sharedFiles.isNotEmpty()) {
                Row(verticalAlignment=Alignment.CenterVertically) {
                    Text("待分享 " + m.sharedFiles.size + " 个文件",Modifier.weight(1f))
                    TextButton({ m.sharedFiles = emptyList() }) { Text("取消") }
                    if (m.phase == Phase.CHAT) Button({
                        m.sendFiles(m.sharedFiles)
                        m.sharedFiles = emptyList()
                    }) { Text("发送文件") }
                }
            } else if (m.sharedFile != null) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("待分享的文件", Modifier.weight(1f))
                    TextButton({ m.sharedFile = null }) { Text("取消") }
                    if (m.phase == Phase.CHAT) Button({
                        m.sendFile(m.sharedFile)
                        m.sharedFile = null
                    }) { Text("发送文件") }
                }
            } else if (m.phase != Phase.CHAT && m.draft.isNotEmpty()) {
                Text("已接收分享文字，连接后可编辑并发送", color = teal)
            }
            when (m.phase) {
                Phase.HOME -> Home(m) {
                    scan.launch(ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                        .setOrientationLocked(false).setBeepEnabled(false).setPrompt("扫描 Trand 配对二维码"))
                }
                Phase.WAIT -> Column(full.weight(1f).verticalScroll(rememberScrollState()), Arrangement.Center, Alignment.CenterHorizontally) {
                    if (m.verify.isNotEmpty()) {
                        var rememberPeer by remember(m.verify) { mutableStateOf(false) }
                        Text("与 " + m.peer + " 配对", fontSize = 22.sp)
                        Text("核对两台设备上的数字，若不同请拒绝。", color = muted)
                        Text(m.verify, fontSize = 48.sp, color = teal, fontWeight = FontWeight.Bold)
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(rememberPeer, { rememberPeer = it })
                            Text("记住此设备，双方同意后可免确认连接")
                        }
                        Button({ m.pair("confirm",rememberPeer) }) { Text("数字一致，同意连接") }
                        TextButton({ m.end("已拒绝连接") }) { Text("拒绝") }
                    } else if (m.invitation.isEmpty()) {
                        CircularProgressIndicator()
                        Text(m.waiting.ifEmpty { "正在连接…" })
                    } else {
                        Text("等待另一台设备加入", fontSize = 22.sp, fontWeight = FontWeight.Bold)
                        if (m.invitation.startsWith("trand-pair1-")) {
                            val bitmap = remember(m.invitation) {
                                BarcodeEncoder().encodeBitmap(m.invitation, BarcodeFormat.QR_CODE, 768, 768).asImageBitmap()
                            }
                            Image(bitmap, "配对二维码", Modifier.size(260.dp), filterQuality = FilterQuality.None)
                        }
                        Text("邀请有效期 5 分钟，仅私发给对方。", Modifier.padding(vertical = 12.dp), color = muted)
                        Button({ copy(m.invitation) }) { Text("复制邀请") }
                    }
                }
                Phase.CHAT -> {
                    Text("已连接 · 加密直连 · 结束后清空", color = teal, fontSize = 13.sp)
                    if (!notificationsAllowed && android.os.Build.VERSION.SDK_INT >= 33) {
                        TextButton({ permission.launch(android.Manifest.permission.POST_NOTIFICATIONS) }) {
                            Text("开启通知，在后台查看传输进度")
                        }
                    }
                    BatchPanel(m)
                    val list = rememberLazyListState()
                    LaunchedEffect(m.items.lastOrNull()?.id) {
                        if (m.items.isNotEmpty()) list.scrollToItem(m.items.lastIndex)
                    }
                    LazyColumn(full.weight(1f), state = list, verticalArrangement = Arrangement.spacedBy(10.dp),
                        contentPadding = PaddingValues(vertical = 16.dp)) {
                        items(m.items, key = { it.id }) { item ->
                            if (item.batch != null) {
                                Card(onClick={m.panel=item.batch},modifier=full) {
                                    Column(Modifier.padding(14.dp)) {
                                        Text(item.body,color=teal,fontWeight=FontWeight.Bold)
                                        Text(item.status,fontSize=13.sp)
                                        if (item.busy && item.percent>=0)
                                            LinearProgressIndicator(progress={item.percent/100f},modifier=full)
                                        Text(if(item.offer) "选择接收文件 ›" else "查看详情 ›",color=teal)
                                    }
                                }
                            } else Message(item, copy, { m.respond(item.id, null) }) {
                                if (m.saving == null) {
                                    m.saving = item.id
                                    save.launch(item.body)
                                }
                            }
                        }
                    }
                    val valid = remember(m.draft) { m.draft.toByteArray().size <= 65536 }
                    OutlinedTextField(m.draft, { m.draft = it }, full,
                        placeholder = { Text("输入文字") }, maxLines = 4, isError = !valid,
                        shape = RoundedCornerShape(16.dp))
                    Row(full, verticalAlignment = Alignment.CenterVertically) {
                        TextButton({
                            m.picking = true
                            open.launch(arrayOf("*/*"))
                        }, enabled = !m.picking && m.items.count { it.file && it.busy } < 8) { Text("选择文件") }
                        Spacer(Modifier.weight(1f))
                        if (!valid) Text("超过 64 KiB", color = MaterialTheme.colorScheme.error)
                        Button(m::send, enabled = valid && m.draft.isNotBlank() && m.items.none { !it.file && it.busy }) { Text("发送") }
                    }
                }
            }
        }
    }
}

@Composable
private fun Home(m: ChatModel, scan: () -> Unit) {
    Column(full.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Text("附近设备", color = ink, fontWeight = FontWeight.Bold, fontSize = 28.sp)
        Text("打开时对局域网可见。选择设备开始临时会话。", color = muted)
        Row(full, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Button({ m.pair("show") }, Modifier.weight(1f)) { Text("我的二维码") }
            FilledTonalButton(scan, Modifier.weight(1f)) { Text("扫一扫") }
        }
        if (m.devices.isEmpty()) Text("未发现设备时，可扫码或粘贴邀请。", color = muted)
        m.devices.forEach { d ->
            Surface(full,shape = RoundedCornerShape(18.dp)) {
                Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(d.name, fontWeight = FontWeight.Bold)
                        Text(d.platform + " · " + d.id.take(6), color = muted)
                    }
                    Button({m.pair("dial",d.id)}) { Text("连接") }
                }
            }
        }
        var expanded by remember { mutableStateOf(false) }
        TextButton({expanded = !expanded}) { Text("本机昵称和可信设备 · " + m.trusted.size) }
        if (expanded) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(m.nickname, {if(it.length<=24) m.nickname=it},Modifier.weight(1f),
                    label={Text("本机昵称")},singleLine=true)
                TextButton({m.pair("rename",m.nickname.trim())},enabled=m.nickname.isNotBlank()){Text("保存")}
            }
            m.trusted.forEachIndexed { index, name ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(name, Modifier.weight(1f))
                    TextButton({m.pair("forget",index)}) { Text("忘记") }
                }
            }
        }
        Surface(full, shape = RoundedCornerShape(22.dp)) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("原版文字邀请", fontSize = 18.sp, fontWeight = FontWeight.Bold)
                Text("仅交给信任的人，持有邀请的人可直接加入。", color = muted)
                OutlinedButton({ m.start(true) }, full) { Text("创建原版邀请") }
            }
        }
        Surface(full, shape = RoundedCornerShape(22.dp)) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("接受邀请", fontSize = 20.sp, fontWeight = FontWeight.Bold)
                OutlinedTextField(m.ticket, { if (it.length <= 1024) m.ticket = it }, full,
                    placeholder = { Text("粘贴对方的邀请") }, singleLine = true)
                OutlinedButton({ m.start(false) }, full, enabled = m.ticket.isNotBlank()) { Text("加入会话") }
            }
        }
        Text("只保留最近 200 条。会话结束后清空，已保存的文件和剪贴板内容保留。", color = muted, fontSize = 13.sp)
    }
}

@Composable
private fun Message(item: Item, copy: (String) -> Unit, decline: () -> Unit, accept: () -> Unit) {
    val mine = item.id > 0
    Box(full, contentAlignment = if (mine) Alignment.CenterEnd else Alignment.CenterStart) {
        Surface(Modifier.fillMaxWidth(.86f), shape = RoundedCornerShape(16.dp), color = if (mine) mint else Color.White) {
            Column(Modifier.padding(horizontal = 14.dp, vertical = 9.dp)) {
                if (item.file) Text("文件", color = teal, fontSize = 12.sp)
                MessageBody(item.body)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(item.status, Modifier.weight(1f), fontSize = 12.sp, color = muted)
                    if (!item.file) TextButton({ copy(item.body) }) { Text("复制") }
                    if (item.offer) {
                        TextButton(decline) { Text("拒绝") }
                        TextButton(accept) { Text("另存为") }
                    }
                }
            }
        }
    }
}

// Avoid shaping an entire 64 KiB unbroken string, even when reading the full message.
internal fun messageParts(text: String): List<String> = buildList {
    var offset = 0
    while (offset < text.length) {
        var next = minOf(offset + 512, text.length)
        if (next < text.length && text[next - 1].isHighSurrogate()) next--
        add(text.substring(offset, next))
        offset = next
    }
}

@Composable
private fun MessageBody(body: String) {
    if (body.length <= 512) {
        Text(body)
        return
    }
    val parts = remember(body) { messageParts(body) }
    var expanded by remember(body) { mutableStateOf(false) }
    Text(parts.first(), maxLines = 5, overflow = TextOverflow.Ellipsis)
    TextButton({ expanded = true }) { Text("查看全文") }
    if (expanded) {
        AlertDialog(
            onDismissRequest = { expanded = false },
            title = { Text("消息全文") },
            text = {
                LazyColumn(Modifier.heightIn(max = 440.dp)) {
                    items(parts) { Text(it) }
                }
            },
            confirmButton = { TextButton({ expanded = false }) { Text("关闭") } }
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun BatchPanel(m:ChatModel) {
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { m.tree(it) }
    val active = m.items.filter { it.batch!=null && (it.busy || it.offer) }
    if (active.isNotEmpty()) {
        TextButton({m.panel=active.first().batch},modifier=full) {
            Text("任务 " + active.size + " · " + active.first().status, maxLines=2,overflow=TextOverflow.Ellipsis)
        }
    }
    val id=m.panel ?: return
    val v=m.batches[id] ?: return
    val rows=v.getJSONArray("rows")
    val offer=v.getBoolean("offer")
    val selected=remember(id) { List(rows.length()) { true }.toMutableStateList() }
    var confirm by remember(id) { mutableStateOf(false) }
    fun cancel(index:Int?) {
        m.batch("Cancel",org.json.JSONArray().put(id).put(index ?: org.json.JSONObject.NULL))
    }
    if (confirm) AlertDialog(onDismissRequest={confirm=false},title={Text("取消全部未完成任务？")},
        text={Text("已保存的文件将保留。")},
        confirmButton={TextButton({cancel(null);confirm=false}){Text("取消全部")}},
        dismissButton={TextButton({confirm=false}){Text("继续传输")}})
    ModalBottomSheet(onDismissRequest={m.panel=null}) {
        Column(full.padding(horizontal=18.dp)) {
            Text("传输任务",fontSize=20.sp,fontWeight=FontWeight.Bold)
            androidx.compose.foundation.lazy.LazyRow {
                items(m.items.filter { it.batch!=null }) { item ->
                    FilterChip(item.batch==id,{m.panel=item.batch},{Text(item.body+" · "+m.batches[checkNotNull(item.batch)]?.getJSONArray("rows")?.getJSONObject(0)?.getString("name")?.take(8))})
                    Spacer(Modifier.width(8.dp))
                }
            }
            Text(v.getString("summary"),fontSize=14.sp)
            if (offer) Row(verticalAlignment=Alignment.CenterVertically) {
                Checkbox(selected.all { it },{ checked -> selected.indices.forEach { selected[it]=checked } })
                Text("全选")
                Spacer(Modifier.weight(1f))
                TextButton({cancel(null)}) {Text("拒绝")}
                Button({
                    m.pendingTree=id to selected.indices.filter { selected[it] }
                    picker.launch(null)
                },enabled=selected.any { it } && m.pendingTree==null) { Text("接收 " + selected.count { it } + " 项") }
            } else if (v.getBoolean("busy")) {
                TextButton({confirm=true}) {Text("取消全部")}
            } else if (v.getBoolean("retry")) {
                Button({m.batch("Retry",id)}) {Text("重试失败项")}
            }
            LazyColumn(full.heightIn(max=430.dp)) {
                items(rows.length()) { i ->
                    val row=rows.getJSONObject(i)
                    val size=row.optLong("size",-1)
                    val done=row.getLong("done")
                    Row(verticalAlignment=Alignment.CenterVertically,modifier=full.padding(vertical=8.dp)) {
                        if (offer) Checkbox(selected[i],{selected[i]=it})
                        Column(Modifier.weight(1f)) {
                            Text(row.getString("name"),maxLines=2,overflow=TextOverflow.Ellipsis)
                            Text(row.getString("state")+" · "+if(size<0) "大小未知" else
                                android.text.format.Formatter.formatShortFileSize(LocalContext.current,done)+" / "+
                                android.text.format.Formatter.formatShortFileSize(LocalContext.current,size),fontSize=13.sp,color=muted)
                            if (size>0 && row.getBoolean("cancel")) LinearProgressIndicator(progress={done.toFloat()/size},modifier=full)
                        }
                        if (row.getBoolean("cancel")) TextButton({cancel(i)}) {Text("取消")}
                    }
                }
            }
        }
    }
}
