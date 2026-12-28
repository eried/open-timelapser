package org.opentimelapser.opentimelapser

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import java.io.File
import kotlin.concurrent.thread

/** Folders, files, cards and finished videos: what Windows does with its own dialogs. */
class Files(private val window: Activity, private val channel: MethodChannel) : MethodChannel.MethodCallHandler {
    private var waiting: MethodChannel.Result? = null
    private val mounts = object : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) = look()
    }

    init {
        channel.setMethodCallHandler(this)
        val f = IntentFilter().apply {
            addAction(Intent.ACTION_MEDIA_MOUNTED)
            addAction(Intent.ACTION_MEDIA_UNMOUNTED)
            addAction(Intent.ACTION_MEDIA_REMOVED)
            addAction(Intent.ACTION_MEDIA_BAD_REMOVAL)
            addDataScheme("file")
        }
        window.registerReceiver(mounts, f)
    }

    fun close() = window.unregisterReceiver(mounts)

    /** Something may have changed: a card came or went, or access was given. */
    fun look() = channel.invokeMethod("look", null)

    override fun onMethodCall(call: MethodCall, result: MethodChannel.Result) {
        when (call.method) {
            "root" -> {
                // Makes the app's folder on the shared storage, where a cable can bring files.
                window.getExternalFilesDir(null)
                model()
                result.success(window.filesDir.path)
            }
            "movies" -> result.success(File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES), "Open Timelapser").path)
            "pictures" -> result.success(File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES), "Open Timelapser").path)
            "access" -> result.success(Environment.isExternalStorageManager())
            "ask_access" -> {
                val own = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${window.packageName}"))
                try {
                    window.startActivity(own)
                } catch (e: ActivityNotFoundException) {
                    window.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
                }
                result.success(null)
            }
            "cards" -> result.success(cards())
            "folder" -> pick(Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), FOLDER, result)
            "file" -> {
                val kinds = (call.arguments as List<*>).map { it as String }
                val i = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(kinds.singleOrNull() ?: "*/*")
                if (kinds.size > 1) i.putExtra(Intent.EXTRA_MIME_TYPES, kinds.toTypedArray())
                pick(i, FILE, result)
            }
            "made" -> MediaScannerConnection.scanFile(window.applicationContext, arrayOf(call.arguments as String), null) { _, uri -> window.runOnUiThread { result.success(uri?.toString()) } }
            "play" -> start(Intent(Intent.ACTION_VIEW), call.arguments as String, result)
            "share" -> start(Intent(Intent.ACTION_SEND), call.arguments as String, result)
            "web" -> try {
                window.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(call.arguments as String)))
                result.success(null)
            } catch (e: ActivityNotFoundException) {
                result.error("none", "No app on this phone can do that.", null)
            }
            "busy" -> {
                val a = call.arguments as Map<*, *>
                if (a["ask"] == true && Build.VERSION.SDK_INT >= 33 && window.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED && !asked) {
                    asked = true
                    window.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 0)
                }
                Working.show(window.applicationContext, a["text"] as String, (a["part"] as Number?)?.toDouble())
                result.success(null)
            }
            "idle" -> {
                Working.end(window.applicationContext)
                result.success(null)
            }
            "over" -> {
                Working.over(window.applicationContext, call.arguments as String)
                result.success(null)
            }
            else -> result.notImplemented()
        }
    }

    /** The AI model, put where the in-betweener can read it. */
    private fun model() {
        val dir = File(window.filesDir, "rife-v4.6")
        for (name in window.assets.list("rife-v4.6").orEmpty()) {
            val to = File(dir, name)
            if (to.exists()) continue
            dir.mkdirs()
            // Under another name first, so a cut-off copy is never taken for the model.
            val part = File(dir, "$name.part")
            if (runCatching { window.assets.open("rife-v4.6/$name").use { i -> part.outputStream().use { i.copyTo(it) } } }.isFailure) {
                // A full phone has no room for it. The app opens all the same, and the next start tries again.
                part.delete()
                return
            }
            part.renameTo(to)
        }
    }

    /** Cards and cameras: every mounted drive but the phone's own. */
    private fun cards(): List<Map<String, String>> {
        val s = window.getSystemService(Context.STORAGE_SERVICE) as StorageManager
        return s.storageVolumes.filter { !it.isPrimary && it.state == Environment.MEDIA_MOUNTED }.mapNotNull { v ->
            // Drives on a cable are kept out of the usual place.
            val at = v.directory ?: v.uuid?.let { File("/mnt/media_rw/$it") } ?: return@mapNotNull null
            mapOf("name" to v.getDescription(window), "path" to at.path)
        }
    }

    private fun pick(i: Intent, request: Int, result: MethodChannel.Result) {
        waiting?.success(null)
        waiting = result
        try {
            @Suppress("DEPRECATION")
            window.startActivityForResult(i, request)
        } catch (e: ActivityNotFoundException) {
            waiting = null
            result.error("none", "This phone has no file picker.", null)
        }
    }

    /** The picker closed. Says whether the answer was ours. */
    fun picked(request: Int, code: Int, data: Intent?): Boolean {
        if (request != FOLDER && request != FILE) return false
        val r = waiting ?: return true
        waiting = null
        val uri = data?.data
        if (code != Activity.RESULT_OK || uri == null) {
            r.success(null)
            return true
        }
        if (request == FOLDER) {
            val at = place(DocumentsContract.getTreeDocumentId(uri), uri)
            if (at == null) r.error("place", "This folder can't be opened directly. Pick one on the phone itself or on a card.", null) else r.success(at.path)
            return true
        }
        val at = pathOf(uri)
        if (at != null && at.canRead()) {
            r.success(at.path)
        } else {
            // From another app: a copy of our own. For a long video that takes minutes.
            channel.invokeMethod("copying", null)
            thread {
                val copy = runCatching { copy(uri) }
                val why = if (copy.exceptionOrNull() is NoRoom) "There is not enough room on the phone to copy this file." else "This file could not be read."
                window.runOnUiThread { copy.fold({ r.success(it.path) }, { r.error("copy", why, null) }) }
            }
        }
        return true
    }

    /** `primary:Movies/a.mp4` or `1234-ABCD:DCIM` as a place in the file system. */
    private fun place(id: String, uri: Uri): File? {
        if (uri.authority != "com.android.externalstorage.documents") {
            return if (id.startsWith("raw:")) File(id.removePrefix("raw:")) else null
        }
        val (drive, rest) = id.split(':', limit = 2).let { it[0] to it.getOrElse(1) { "" } }
        val base = when (drive) {
            "primary" -> Environment.getExternalStorageDirectory()
            "home" -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
            else -> cards().map { File(it.getValue("path")) }.firstOrNull { it.name.equals(drive, true) } ?: File("/storage/$drive")
        }
        return File(base, rest)
    }

    private fun pathOf(uri: Uri): File? {
        if (!DocumentsContract.isDocumentUri(window, uri)) return null
        val id = DocumentsContract.getDocumentId(uri)
        place(id, uri)?.let { return it }
        // The gallery's own numbers.
        val n = id.substringAfter(':').toLongOrNull() ?: return null
        @Suppress("DEPRECATION")
        val column = MediaStore.MediaColumns.DATA
        return runCatching {
            window.contentResolver.query(MediaStore.Files.getContentUri("external", n), arrayOf(column), null, null, null)?.use { if (it.moveToFirst()) it.getString(0)?.let(::File) else null }
        }.getOrNull()
    }

    private class NoRoom : Exception()

    /** With the name and date it had there: a camera's clip says with them when it was recorded and how long. */
    private fun copy(uri: Uri): File {
        var name = "file"
        var size = 0L
        var changed = 0L
        window.contentResolver.query(uri, null, null, null, null)?.use { c ->
            fun number(column: String): Long = c.getColumnIndex(column).let { if (it < 0 || c.isNull(it)) 0L else c.getLong(it) }
            if (c.moveToFirst()) {
                val at = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                if (at >= 0) name = c.getString(at) ?: name
                size = number(OpenableColumns.SIZE)
                // Files say it in thousandths, the gallery in seconds.
                changed = number(DocumentsContract.Document.COLUMN_LAST_MODIFIED).takeIf { it > 0 } ?: (number(MediaStore.MediaColumns.DATE_MODIFIED) * 1000)
            }
        }
        // Kept with the project's other files, because the project goes on using it. The engine removes videos once
        // they are imported. Each has a folder of its own, so two of one name don't meet.
        val dir = File(window.filesDir, "picked/${System.currentTimeMillis()}").apply { mkdirs() }
        try {
            if (size > dir.usableSpace) throw NoRoom()
            val to = File(dir, name.replace(Regex("[/\\\\:]"), " "))
            window.contentResolver.openInputStream(uri)!!.use { i -> to.outputStream().use { i.copyTo(it) } }
            if (changed > 0) to.setLastModified(changed)
            return to
        } catch (e: Exception) {
            dir.deleteRecursively()
            throw e
        }
    }

    /** Hands a finished video, known to the gallery as `uri`, to another app. */
    private fun start(i: Intent, uri: String, result: MethodChannel.Result) {
        val u = Uri.parse(uri)
        i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        if (i.action == Intent.ACTION_SEND) i.setType("video/mp4").putExtra(Intent.EXTRA_STREAM, u) else i.setDataAndType(u, "video/mp4")
        try {
            window.startActivity(if (i.action == Intent.ACTION_SEND) Intent.createChooser(i, null) else i)
            result.success(null)
        } catch (e: ActivityNotFoundException) {
            result.error("none", "No app on this phone can do that.", null)
        }
    }

    private companion object {
        const val FOLDER = 71
        const val FILE = 72
        var asked = false
    }
}
