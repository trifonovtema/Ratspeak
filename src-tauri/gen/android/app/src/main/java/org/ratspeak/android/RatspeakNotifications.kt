package org.ratspeak.android

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.net.Uri
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.charset.CodingErrorAction
import java.util.concurrent.atomic.AtomicInteger

/** Application-context delivery for the existing Rust notification policy. */
object RatspeakNotifications {
    internal const val ACTION_OPEN = "org.ratspeak.android.OPEN_NOTIFICATION"
    internal const val ROUTE_EXTRA = "notification_route"
    internal const val SENT = 0
    internal const val PERMISSION_DENIED = 1
    internal const val INVALID_PAYLOAD = 2
    internal const val DELIVERY_FAILED = 3
    private const val MAX_PAYLOAD_CHARS = 16 * 1024
    private val generatedId = AtomicInteger(5_000_000)
    private val hashPattern = Regex("^[0-9a-f]{32}$")
    private val sessionPattern = Regex("^[0-9a-f]{16}$")
    private val roomPattern = Regex("^(?:[0-9a-f]{2}){1,256}$")
    private val alertChannels = setOf(
        RatspeakService.MSG_CHANNEL_ID,
        RatspeakService.CALL_CHANNEL_ID,
        RatspeakService.SOS_CHANNEL_ID,
    )
    // This fork: a call the app rings for by itself (RatspeakAlertSound)
    // posts here, a calls channel of no sound, so the ring stays its only
    // sound while it still shows on top and on a locked screen.
    internal const val CALL_QUIET_CHANNEL_ID = "ratspeak_calls_ringing"
    // This fork: an SOS alarm vibrates long, as the in-app alert does.
    private val SOS_VIBRATION = longArrayOf(0L, 400L, 200L, 400L, 200L, 400L)

    @JvmStatic
    fun initialize(context: Context) {
        try {
            // The pre-super Activity bootstrap can precede System.loadLibrary.
            // MainActivity repeats this after super.onCreate. Native OnceLock
            // makes subsequent Activity/service initialization harmless.
            nativeInitialize(context.applicationContext)
        } catch (_: UnsatisfiedLinkError) {
            // No fallback through Wry or an Activity-owned plugin.
        }
    }

    @JvmStatic
    private external fun nativeInitialize(context: Context)

    @JvmStatic
    fun show(context: Context, serialized: String): Int =
        deliver(context.applicationContext, serialized, AndroidDelivery)

    /** Cancels the message and call alerts still shown; the service's own card stays. */
    @JvmStatic
    fun withdrawAll(context: Context): Int = try {
        val manager = context.applicationContext.getSystemService(NotificationManager::class.java)
        for (shown in manager.activeNotifications) {
            val alert = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                shown.notification.channelId.let {
                    it in alertChannels || it == CALL_QUIET_CHANNEL_ID
                }
            } else {
                shown.id != RatspeakService.NOTIFICATION_ID
            }
            if (alert) manager.cancel(shown.tag, shown.id)
        }
        SENT
    } catch (_: Exception) {
        DELIVERY_FAILED
    }

    /**
     * This fork: withdraws the SOS alarms once the app is in front of the
     * user (RatspeakAlertSound.screenShown), where the page shows the SOS;
     * with a route ("lxmf:<hash>", the alert's group), only that contact's,
     * whose SOS is over.
     */
    @JvmStatic
    @JvmOverloads
    fun withdrawSos(context: Context, route: String? = null): Int = try {
        val manager = context.applicationContext.getSystemService(NotificationManager::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            for (shown in manager.activeNotifications) {
                if (shown.notification.channelId == RatspeakService.SOS_CHANNEL_ID &&
                    (route == null || shown.notification.group == route)
                ) {
                    manager.cancel(shown.tag, shown.id)
                }
            }
        }
        SENT
    } catch (_: Exception) {
        DELIVERY_FAILED
    }

    internal data class Payload(
        val title: String,
        val body: String,
        val route: String?,
        val id: Int?,
        val channel: String,
        // This fork: the app rings for this call by itself (alert_sound.rs).
        val silent: Boolean = false,
    )

    internal interface Delivery {
        fun permitted(context: Context): Boolean
        fun post(context: Context, id: Int, notification: Notification)
    }

    private object AndroidDelivery : Delivery {
        override fun permitted(context: Context): Boolean =
            (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
                PackageManager.PERMISSION_GRANTED) &&
                NotificationManagerCompat.from(context).areNotificationsEnabled()

        @SuppressLint("MissingPermission")
        override fun post(context: Context, id: Int, notification: Notification) {
            // deliver checks runtime permission first. Revocation between this
            // check and Binder delivery is handled by its SecurityException path.
            NotificationManagerCompat.from(context).notify(id, notification)
        }
    }

    internal fun deliver(context: Context, serialized: String, delivery: Delivery): Int {
        val payload = parsePayload(serialized) ?: return INVALID_PAYLOAD
        return try {
            if (!delivery.permitted(context)) return PERMISSION_DENIED
            val call = payload.channel == RatspeakService.CALL_CHANNEL_ID
            val quietCall = call && (payload.silent || RatspeakAlertSound.isRinging())
            val channel = if (quietCall) CALL_QUIET_CHANNEL_ID else payload.channel
            ensureChannel(context, channel)
            val id = payload.id ?: generatedId.getAndUpdate { current ->
                if (current == Int.MAX_VALUE) 5_000_000 else current + 1
            }
            val intent = notificationIntent(context, payload.route)
            val pendingIntent = PendingIntent.getActivity(
                context, id, intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            val sos = payload.channel == RatspeakService.SOS_CHANNEL_ID
            val builder = NotificationCompat.Builder(context, channel)
                .setContentTitle(payload.title)
                .setContentText(payload.body)
                .setAutoCancel(true)
                .setOngoing(false)
                .setPriority(
                    if (call || sos) NotificationCompat.PRIORITY_MAX
                    else NotificationCompat.PRIORITY_DEFAULT
                )
                // Before Android 8 the alert itself carries the sound.
                .setDefaults(
                    if (quietCall) Notification.DEFAULT_LIGHTS else Notification.DEFAULT_ALL
                )
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                // This fork: a contact's alerts share one id, so every new
                // message sounds; only an update of the same call stays quiet.
                .setOnlyAlertOnce(call)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentIntent(pendingIntent)
            if (call) {
                builder.setCategory(NotificationCompat.CATEGORY_CALL)
                    .setFullScreenIntent(pendingIntent, true)
            }
            if (sos) {
                builder.setCategory(NotificationCompat.CATEGORY_ALARM)
                    .setFullScreenIntent(pendingIntent, true)
            }
            payload.route?.let { builder.setGroup(it) }
            val notification = builder.build()
            // An SOS repeats its alarm until it is seen (RatspeakAlertSound.screenShown).
            if (sos) notification.flags = notification.flags or Notification.FLAG_INSISTENT
            delivery.post(context, id, notification)
            SENT
        } catch (_: SecurityException) {
            PERMISSION_DENIED
        } catch (_: Exception) {
            // Rust logs only the stable result code, never title/body/route.
            DELIVERY_FAILED
        }
    }

    private fun ensureChannel(context: Context, id: String) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java)
        if (manager.getNotificationChannel(id) != null) return
        if (id == RatspeakService.SOS_CHANNEL_ID) {
            manager.createNotificationChannel(sosChannel(context))
            return
        }
        if (id == CALL_QUIET_CHANNEL_ID) {
            manager.createNotificationChannel(quietCallChannel())
            return
        }
        val calls = id == RatspeakService.CALL_CHANNEL_ID
        val channel = NotificationChannel(
            // This fork: the app's language.
            id, RatspeakLanguage.t(context, if (calls) "Calls" else "Messages"), NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = RatspeakLanguage.t(context, if (calls) "Incoming call notifications" else "New message notifications")
            if (calls) {
                enableVibration(true)
                lockscreenVisibility = Notification.VISIBILITY_PUBLIC
            }
        }
        manager.createNotificationChannel(channel)
    }

    /** This fork: calls while the app rings by itself; the ring is their sound. */
    @RequiresApi(Build.VERSION_CODES.O)
    internal fun quietCallChannel(): NotificationChannel = NotificationChannel(
        CALL_QUIET_CHANNEL_ID, RatspeakLanguage.t(null, "Calls while ringing"), NotificationManager.IMPORTANCE_HIGH,
    ).apply {
        description = RatspeakLanguage.t(null, "Incoming calls while Ratspeak plays its own ring")
        setSound(null, null)
        enableVibration(false)
        lockscreenVisibility = Notification.VISIBILITY_PUBLIC
    }

    /**
     * This fork: the SOS channel. Its sound is the app's own siren
     * (res/raw/ratspeak_sos_siren.wav), as an alarm, repeated until it is seen.
     */
    @RequiresApi(Build.VERSION_CODES.O)
    internal fun sosChannel(context: Context): NotificationChannel {
        val sound = Uri.Builder()
            .scheme(ContentResolver.SCHEME_ANDROID_RESOURCE)
            .authority(context.packageName)
            // By name: a channel keeps its sound for good, and a resource id
            // can change in the next build.
            .appendPath("raw")
            .appendPath("ratspeak_sos_siren")
            .build()
        return NotificationChannel(
            RatspeakService.SOS_CHANNEL_ID, "SOS", NotificationManager.IMPORTANCE_HIGH,
        ).apply {
            description = RatspeakLanguage.t(context, "A contact's SOS: a siren until it is seen")
            setSound(
                sound,
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_ALARM)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                    .build(),
            )
            enableVibration(true)
            vibrationPattern = SOS_VIBRATION
            lockscreenVisibility = Notification.VISIBILITY_PUBLIC
        }
    }

    internal fun notificationIntent(context: Context, route: String?): Intent {
        require(route == null || validRoute(route))
        return Intent(context, MainActivity::class.java).apply {
            action = ACTION_OPEN
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or
                Intent.FLAG_ACTIVITY_SINGLE_TOP
            if (route != null) putExtra(ROUTE_EXTRA, route)
        }
    }

    internal fun routeFromIntent(intent: Intent?): String? {
        if (intent?.action != ACTION_OPEN) return null
        return try {
            intent.getStringExtra(ROUTE_EXTRA)?.takeIf(::validRoute)
        } catch (_: Exception) {
            null
        }
    }

    internal fun parsePayload(serialized: String): Payload? {
        if (serialized.length > MAX_PAYLOAD_CHARS) return null
        return try {
            val json = JSONObject(serialized)
            val title = json.opt("title") as? String ?: return null
            val body = json.opt("body") as? String ?: return null
            val channel = json.opt("channel") as? String ?: return null
            if (title.codePointCount(0, title.length) > 512 ||
                body.codePointCount(0, body.length) > 2048 ||
                channel !in alertChannels
            ) return null
            val route = if (json.isNull("route")) null else json.opt("route") as? String ?: return null
            if (route != null && !validRoute(route)) return null
            val id = if (json.isNull("id")) null else json.opt("id") as? Int ?: return null
            val silent = json.optBoolean("silent", false)
            Payload(title, body, route, id, channel, silent)
        } catch (_: Exception) {
            null
        }
    }

    internal fun validRoute(route: String): Boolean {
        if (route.length > 554) return false
        val kind = route.substringBefore(':', "")
        val value = route.substringAfter(':', "")
        return when (kind) {
            "lxmf", "lxst" -> hashPattern.matches(value)
            "lrgp" -> sessionPattern.matches(value)
            "channels" -> {
                val hub = value.substringBefore(':', "")
                val encoded = value.substringAfter(':', "")
                if (!hashPattern.matches(hub) || !roomPattern.matches(encoded)) return false
                val bytes = ByteArray(encoded.length / 2) { index ->
                    encoded.substring(index * 2, index * 2 + 2).toInt(16).toByte()
                }
                val room = try {
                    Charsets.UTF_8.newDecoder()
                        .onMalformedInput(CodingErrorAction.REPORT)
                        .onUnmappableCharacter(CodingErrorAction.REPORT)
                        .decode(ByteBuffer.wrap(bytes)).toString()
                } catch (_: Exception) {
                    return false
                }
                room.isNotEmpty() && room == room.trim(::isRouteWhitespace) &&
                    room.none { it.code <= 0x1f || it.code == 0x7f }
            }
            else -> false
        }
    }

    // Keep routing identical to the frontend's ECMAScript String.trim rather
    // than Java/Kotlin's different Unicode whitespace definitions.
    private fun isRouteWhitespace(character: Char): Boolean = when (character.code) {
        in 0x09..0x0d, 0x20, 0xa0, 0x1680, in 0x2000..0x200a,
        0x2028, 0x2029, 0x202f, 0x205f, 0x3000, 0xfeff -> true
        else -> false
    }
}
