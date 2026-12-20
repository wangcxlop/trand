package dev.trand.app

import android.app.Application
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class TrandApp : Application() {
    // One in-memory session shared by the activity and the foreground service.
    internal val chat by lazy { ChatModel(this) }
    private val vault by lazy { AtomicFile(File(noBackupFilesDir, "paired.v1")) }

    private fun key(): SecretKey {
        val alias = "trand.peers.v1"
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance("AES", "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
        }.generateKey()
    }

    // Invoked from a Rust blocking worker. Only profile and pair credentials are persisted.
    @Synchronized fun loadVault(): ByteArray? = runCatching {
        if (!vault.baseFile.exists()) return byteArrayOf()
        val data = vault.readFully()
        Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, data, 0, 12))
            doFinal(data, 12, data.size - 12)
        }
    }.getOrNull()

    @Synchronized fun saveVault(bytes: ByteArray): Boolean = runCatching {
        val data = Cipher.getInstance("AES/GCM/NoPadding").run {
            init(Cipher.ENCRYPT_MODE, key())
            check(iv.size == 12)
            iv + doFinal(bytes)
        }
        val stream = vault.startWrite()
        try {
            stream.write(data)
            vault.finishWrite(stream)
        } catch (e: Exception) {
            vault.failWrite(stream)
            throw e
        }
        vault.readFully().contentEquals(data)
    }.getOrDefault(false)
}
