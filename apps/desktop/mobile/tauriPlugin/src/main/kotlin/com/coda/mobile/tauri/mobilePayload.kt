package com.coda.mobile.tauri

import android.content.Context
import android.content.res.AssetManager
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.util.Comparator

internal object mobilePayload {
  private val payloadLock = Any()

  fun prepareLocked(context: Context, isStopping: () -> Boolean): File? {
    synchronized(payloadLock) {
      if (isStopping()) return null
      return preparePayload(context, isStopping)
    }
  }

  private fun preparePayload(context: Context, isStopping: () -> Boolean): File {
    removeProgramDirectory(File(context.cacheDir, "browserUploads"))
    val directory = File(context.filesDir, "app")
    val nextDirectory = File(context.filesDir, "appNext")
    val previousDirectory = File(context.filesDir, "appPrevious")
    if (!directory.exists() && previousDirectory.exists()) {
      Files.move(previousDirectory.toPath(), directory.toPath())
    }
    val revision = context.assets.open("payload/revision.txt").use { input ->
      ByteArrayOutputStream().use { output ->
        copyStream(input, output)
        String(output.toByteArray(), StandardCharsets.UTF_8).trim()
      }
    }
    if (revision.isEmpty()) throw IOException("APK 缺少有效的程序版本标识")
    val installedRevision = File(directory, "revision.txt")
    if (
      installedRevision.isFile &&
      File(directory, "web/index.html").isFile &&
      revision == String(Files.readAllBytes(installedRevision.toPath()), StandardCharsets.UTF_8).trim()
    ) {
      removeProgramDirectory(nextDirectory)
      removeProgramDirectory(previousDirectory)
      return directory
    }
    removeProgramDirectory(nextDirectory)
    copyPayload(context.assets, "payload", nextDirectory, isStopping)
    removeProgramDirectory(previousDirectory)
    if (directory.exists()) Files.move(directory.toPath(), previousDirectory.toPath())
    try {
      Files.move(nextDirectory.toPath(), directory.toPath())
    } catch (error: IOException) {
      if (previousDirectory.exists()) Files.move(previousDirectory.toPath(), directory.toPath())
      throw error
    }
    removeProgramDirectory(previousDirectory)
    return directory
  }

  private fun copyPayload(assets: AssetManager, assetPath: String, destination: File, isStopping: () -> Boolean) {
    if (isStopping()) throw IOException("程序启动已取消")
    val entries = assets.list(assetPath)
    if (!entries.isNullOrEmpty()) {
      if (!destination.isDirectory && !destination.mkdirs()) {
        throw IOException("无法创建程序目录：$destination")
      }
      for (entry in entries) {
        copyPayload(assets, "$assetPath/$entry", File(destination, entry), isStopping)
      }
      return
    }
    assets.open(assetPath).use { input ->
      FileOutputStream(destination).use { output ->
        copyStream(input, output)
      }
    }
  }

  fun removeProgramDirectory(directory: File) {
    if (!directory.exists()) return
    // Files.walk 默认不跟随符号链接；程序清理不会遍历链接指向的数据目录。
    Files.walk(directory.toPath()).use { paths ->
      val entries = paths.sorted(Comparator.reverseOrder()).iterator()
      while (entries.hasNext()) Files.delete(entries.next())
    }
  }

  fun copyStream(input: InputStream, output: OutputStream) {
    val buffer = ByteArray(32768)
    while (true) {
      val count = input.read(buffer)
      if (count == -1) break
      output.write(buffer, 0, count)
    }
  }

  fun openExport(url: String, cookie: String?, method: String): HttpURLConnection {
    val connection = URL(url).openConnection() as HttpURLConnection
    connection.instanceFollowRedirects = false
    connection.connectTimeout = 10000
    connection.readTimeout = 30000
    connection.requestMethod = method
    if (cookie != null) connection.setRequestProperty("Cookie", cookie)
    return connection
  }
}
