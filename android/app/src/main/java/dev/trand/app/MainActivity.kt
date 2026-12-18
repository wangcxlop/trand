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
import androidx.activity.viewModels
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

class MainActivity : ComponentActivity() {
    private val model by viewModels<ChatModel>()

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
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) {
        if (m.picking) m.sendFile(it)
        m.picking = false
    }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        m.saving?.let { m.respond(it, uri) }
        m.saving = null
    }
    BackHandler(m.phase != Phase.HOME) { m.end() }
    MaterialTheme(colorScheme = lightColorScheme(primary = teal, onSurface = ink, surface = Color.White)) {
        Column(Modifier.fillMaxSize().background(Color(0xfff2f6f9)).safeDrawingPadding().imePadding().padding(18.dp)) {
            Row(full, verticalAlignment = Alignment.CenterVertically) {
                Surface(shape = RoundedCornerShape(12.dp), color = teal) {
                    Text("⇄", Modifier.padding(horizontal = 9.dp, vertical = 3.dp), fontSize = 24.sp, color = Color.White)
                }
                Text("Trand", Modifier.padding(start = 10.dp).weight(1f), color = ink, fontSize = 25.sp, fontWeight = FontWeight.Bold)
                if (m.phase == Phase.HOME) Text("局域网直连", color = teal)
                else TextButton({ m.end() }) { Text("结束会话") }
            }
            Spacer(Modifier.height(14.dp))
            if (m.notice.isNotEmpty()) Text(m.notice, color = teal)
            if (m.sharedFile != null) {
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
                Phase.HOME -> Home(m)
                Phase.WAIT -> Column(full.weight(1f), Arrangement.Center, Alignment.CenterHorizontally) {
                    CircularProgressIndicator()
                    Spacer(Modifier.height(24.dp))
                    if (m.invitation.isEmpty()) Text("正在连接…") else {
                        Text("等待另一台设备加入", fontSize = 22.sp, fontWeight = FontWeight.Bold)
                        Text("邀请有效期 5 分钟，仅私发给对方。", Modifier.padding(vertical = 12.dp), color = muted)
                        Button({ copy(m.invitation) }) { Text("复制邀请") }
                    }
                }
                Phase.CHAT -> {
                    Text("已连接 · 加密直连 · 结束后清空", color = teal, fontSize = 13.sp)
                    val list = rememberLazyListState()
                    LaunchedEffect(m.items.lastOrNull()?.id) {
                        if (m.items.isNotEmpty()) list.scrollToItem(m.items.lastIndex)
                    }
                    LazyColumn(full.weight(1f), state = list, verticalArrangement = Arrangement.spacedBy(10.dp),
                        contentPadding = PaddingValues(vertical = 16.dp)) {
                        items(m.items, key = { it.id }) { item ->
                            Message(item, copy, { m.respond(item.id, null) }) {
                                if (m.saving == null) {
                                    m.saving = item.id
                                    save.launch(item.body)
                                }
                            }
                        }
                    }
                    val valid = m.draft.toByteArray().size <= 65536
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
private fun Home(m: ChatModel) {
    Column(full.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Spacer(Modifier.height(20.dp))
        Text("临时会话", color = ink, fontWeight = FontWeight.Bold, fontSize = 32.sp)
        Text("和同一局域网内的另一台设备互发文字与文件。", color = muted)
        Surface(full, shape = RoundedCornerShape(22.dp)) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("发起邀请", fontSize = 20.sp, fontWeight = FontWeight.Bold)
                Text("生成一次性邀请，连接自己的电脑或朋友的设备。", color = muted)
                Button({ m.start(true) }, full) { Text("创建会话") }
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
                Text(item.body)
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
