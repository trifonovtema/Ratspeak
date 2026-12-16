package org.ratspeak.android

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.os.Build

/**
 * This fork: Android's own words (notification channels, the background
 * notification, share errors) in the language chosen in Settings ›
 * Appearance › Language. The page tells it through
 * RatspeakAndroid.setUiLanguage (dashboard/static/js/fork_i18n.js); it is kept
 * for the service, which can start without the page. Upstream's English is
 * the key, so its code stays as it is: wrap a literal in [t].
 */
object RatspeakLanguage {
    private const val PREFS = "ratspeak_fork_language"
    private const val KEY = "language"

    @Volatile
    private var language: String? = null

    private val russian = mapOf(
        "Ratspeak Background" to "Ratspeak в фоне",
        "Keeps mesh network connections active" to "Поддерживает соединения mesh-сети",
        "Messages" to "Сообщения",
        "New message notifications" to "Уведомления о новых сообщениях",
        "Calls" to "Звонки",
        "Incoming call notifications" to "Уведомления о входящих звонках",
        "Calls while ringing" to "Звонки во время звонка приложения",
        "Incoming calls while Ratspeak plays its own ring" to "Входящие звонки, пока Ratspeak звонит сам",
        "SOS" to "SOS",
        "A contact's SOS: a siren until it is seen" to "SOS от контакта: сирена, пока его не увидят",
        "Open Ratspeak to resume" to "Откройте Ratspeak, чтобы продолжить",
        "Microphone active" to "Микрофон включён",
        "Sharing your location" to "Вы делитесь местоположением",
        "Ratspeak is running" to "Ratspeak работает",
        "Active · no peers connected" to "Активен · нет подключённых узлов",
        "Share one photo at a time." to "Делитесь одной фотографией за раз.",
        "Could not save this share. Open Ratspeak and try sharing again." to
            "Не удалось сохранить. Откройте Ratspeak и поделитесь ещё раз.",
        "Ratspeak is still starting. Try sharing again." to "Ratspeak ещё запускается. Поделитесь ещё раз.",
        "Share text or a link up to 64 KiB, or one photo up to 128 MB, then try again." to
            "Поделитесь текстом или ссылкой до 64 КБ или одной фотографией до 128 МБ и попробуйте ещё раз.",
    )

    private val peers = Regex("^Active · (\\d+) peers? connected$")

    private fun current(context: Context?): String {
        language?.let { return it }
        val stored = context?.applicationContext
            ?.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            ?.getString(KEY, null)
        if (context != null) language = stored ?: "en"
        return stored ?: "en"
    }

    /** The words in the chosen language, or the English when unknown. */
    @JvmStatic
    fun t(context: Context?, english: String): String {
        if (current(context) != "ru") return english
        russian[english]?.let { return it }
        peers.matchEntire(english)?.let { m ->
            val n = m.groupValues[1].toLong()
            return "Активен · $n ${plural(n, "узел подключён", "узла подключены", "узлов подключено")}"
        }
        return english
    }

    private fun plural(n: Long, one: String, few: String, many: String): String {
        val tens = n % 100
        val ones = n % 10
        return when {
            tens in 11..14 -> many
            ones == 1L -> one
            ones in 2..4 -> few
            else -> many
        }
    }

    /** Keeps the page's language and renames the existing channels. */
    @JvmStatic
    fun set(context: Context, code: String) {
        val wanted = if (code.lowercase().startsWith("ru")) "ru" else "en"
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putString(KEY, wanted).apply()
        if (language == wanted) return
        language = wanted
        RatspeakService.refreshLanguage()
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val english = russian.entries.associate { (en, ru) -> ru to en }
        for (channel in manager.notificationChannels) {
            // A channel may be renamed; its sound and importance stay its own.
            val name = channel.name?.toString() ?: continue
            val baseName = english[name] ?: name
            val baseDescription = channel.description?.let { english[it] ?: it }
            if (!russian.containsKey(baseName)) continue
            val renamed = NotificationChannel(channel.id, t(context, baseName), channel.importance)
            renamed.description = baseDescription?.let { t(context, it) }
            manager.createNotificationChannel(renamed)
        }
    }
}
