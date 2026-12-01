package com.coda.mobile.tauri

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.system.Os
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.KeyStoreException
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

object mobileVault {
  private const val androidKeyStore = "AndroidKeyStore"
  private const val keyAlias = "app.codabot.vault.master.v1"
  private const val cipherTransform = "AES/GCM/NoPadding"
  private const val gcmTagBits = 128
  private const val gcmIvBytes = 12
  private const val gcmTagBytes = 16

  private val initLock = Any()
  private val vaultLock = Any()

  @Volatile private var nativeLoaded = false
  @Volatile private var runtimeInitialized = false

  @JvmStatic
  fun initRuntime(context: Context) {
    if (runtimeInitialized) return
    val appContext = context.applicationContext ?: context
    synchronized(initLock) {
      if (runtimeInitialized) return
      if (!nativeLoaded) {
        System.loadLibrary("coda_desktop_lib")
        nativeLoaded = true
      }
      nativeInitAndroidRuntime(appContext)
      runtimeInitialized = true
    }
  }

  @JvmStatic
  external fun nativeInitAndroidRuntime(context: Context)

  @JvmStatic
  fun setSecret(context: Context, service: String, account: String, secretBytes: ByteArray) {
    val aad = buildAad(service, account)
    val dir = ensureVaultDir(context)
    val target = File(dir, vaultFileName(aad))
    synchronized(vaultLock) {
      val key = getOrCreateMasterKey()
      val cipher = Cipher.getInstance(cipherTransform)
      cipher.init(Cipher.ENCRYPT_MODE, key)
      cipher.updateAAD(aad)
      val ciphertext = cipher.doFinal(secretBytes)
      val iv = cipher.iv ?: throw GeneralSecurityException("Missing GCM IV from AndroidKeyStore cipher")
      if (iv.size != gcmIvBytes) {
        throw GeneralSecurityException("Unexpected GCM IV length: ${iv.size}")
      }
      val tempFile = File.createTempFile("vault-", ".part", dir)
      var moved = false
      try {
        try {
          Os.chmod(tempFile.absolutePath, 384)
        } catch (_: Exception) {}
        FileOutputStream(tempFile).use { output ->
          output.write(iv)
          output.write(ciphertext)
          output.flush()
          output.fd.sync()
        }
        try {
          Os.chmod(tempFile.absolutePath, 384)
        } catch (_: Exception) {}
        try {
          Files.move(
            tempFile.toPath(),
            target.toPath(),
            StandardCopyOption.REPLACE_EXISTING,
            StandardCopyOption.ATOMIC_MOVE,
          )
        } catch (_: IOException) {
          Files.move(
            tempFile.toPath(),
            target.toPath(),
            StandardCopyOption.REPLACE_EXISTING,
          )
        }
        moved = true
      } finally {
        if (!moved) {
          runCatching { Files.deleteIfExists(tempFile.toPath()) }
        }
      }
    }
  }

  @JvmStatic
  fun getSecret(context: Context, service: String, account: String): ByteArray? {
    val aad = buildAad(service, account)
    val dir = File(File(context.filesDir, "data"), "keystoreVault")
    val target = File(dir, vaultFileName(aad))
    synchronized(vaultLock) {
      if (!target.exists()) return null
      if (!target.isFile) {
        throw IOException("Vault entry is not a regular file")
      }
      val blob = Files.readAllBytes(target.toPath())
      if (blob.size < gcmIvBytes + gcmTagBytes) {
        throw GeneralSecurityException("Vault entry is truncated or corrupted")
      }
      val iv = blob.copyOfRange(0, gcmIvBytes)
      val ciphertext = blob.copyOfRange(gcmIvBytes, blob.size)
      val key = loadExistingMasterKey()
        ?: throw KeyStoreException("AndroidKeyStore master key missing for existing vault entry")
      val cipher = Cipher.getInstance(cipherTransform)
      cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(gcmTagBits, iv))
      cipher.updateAAD(aad)
      return cipher.doFinal(ciphertext)
    }
  }

  @JvmStatic
  fun deleteSecret(context: Context, service: String, account: String): Boolean {
    val aad = buildAad(service, account)
    val dir = File(File(context.filesDir, "data"), "keystoreVault")
    val target = File(dir, vaultFileName(aad))
    synchronized(vaultLock) {
      if (!target.exists()) return false
      if (!target.isFile) {
        throw IOException("Vault entry is not a regular file")
      }
      return Files.deleteIfExists(target.toPath())
    }
  }

  private fun ensureVaultDir(context: Context): File {
    val dataDir = File(context.filesDir, "data")
    if (!dataDir.isDirectory && !dataDir.mkdirs() && !dataDir.isDirectory) {
      throw IOException("Unable to create data directory: $dataDir")
    }
    val dir = File(dataDir, "keystoreVault")
    if (!dir.isDirectory && !dir.mkdirs() && !dir.isDirectory) {
      throw IOException("Unable to create keystoreVault directory: $dir")
    }
    try {
      Os.chmod(dir.absolutePath, 448)
    } catch (_: Exception) {}
    return dir
  }

  private fun buildAad(service: String, account: String): ByteArray {
    if (service.isEmpty() || account.isEmpty()) {
      throw IllegalArgumentException("Vault service and account must be non-empty")
    }
    return "$service\u0000$account".toByteArray(StandardCharsets.UTF_8)
  }

  private fun vaultFileName(aad: ByteArray): String {
    val digest = MessageDigest.getInstance("SHA-256").digest(aad)
    val hex = StringBuilder(digest.size * 2)
    for (byte in digest) {
      val value = byte.toInt() and 0xff
      if (value < 0x10) hex.append('0')
      hex.append(value.toString(16))
    }
    return "$hex.bin"
  }

  private fun loadExistingMasterKey(): SecretKey? {
    val keyStore = KeyStore.getInstance(androidKeyStore)
    keyStore.load(null)
    if (!keyStore.containsAlias(keyAlias)) return null
    val key = keyStore.getKey(keyAlias, null)
    return key as? SecretKey
      ?: throw KeyStoreException("Invalid key type for alias $keyAlias")
  }

  private fun getOrCreateMasterKey(): SecretKey {
    loadExistingMasterKey()?.let { return it }
    val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, androidKeyStore)
    val spec = KeyGenParameterSpec.Builder(
      keyAlias,
      KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
    )
      .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
      .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
      .setKeySize(256)
      .setRandomizedEncryptionRequired(true)
      .build()
    generator.init(spec)
    return generator.generateKey()
  }
}
