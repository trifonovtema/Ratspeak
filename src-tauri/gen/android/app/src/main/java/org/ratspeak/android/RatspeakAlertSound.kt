package org.ratspeak.android

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager

/**
 * This fork: the sounds that must be heard with the app in the background,
 * played from the app process rather than from the page.
 *
 * The incoming ring: Rust starts and stops it from the call itself
 * (crates/ratspeak-runtime/src/voice/ring.rs through alert_sound.rs), so it
 * rings while the window is in the background or gone; the page asks for
 * the same ring through MainActivity, and both reach this one player. It
 * plays on the ring stream (silent and vibrate modes mute it) and vibrates
 * with it unless the phone is set to silent.
 *
 * The SOS siren: the page plays it while a contact's SOS fills the screen
 * (sos.js); Android's page has no Web Audio of its own. It plays as an
 * alarm, for a minute at most.
 */
object RatspeakAlertSound {
    private const val TAG = "RatspeakAlertSound"
    private const val SIREN_MS = 60_000L
    private const val SIREN_RATE = 22_050
    private const val SIREN_HIGH_HZ = 960.0
    private const val SIREN_LOW_HZ = 720.0
    private const val SIREN_GAIN = 0.18
    private val RING_VIBRATION = longArrayOf(0L, 800L, 800L)

    private val handler = Handler(Looper.getMainLooper())
    private var ringTrack: AudioTrack? = null
    // An AudioFocusRequest (API 26+); Any keeps the class off older phones.
    private var ringFocus: Any? = null
    private var ringVibrator: Vibrator? = null
    private var ringModeSet = false
    private var sirenTrack: AudioTrack? = null
    private var sirenStop: Runnable? = null
    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        // Another call (a phone call) takes over: stop ringing over it.
        if (change == AudioManager.AUDIOFOCUS_LOSS) handler.post { stopRingNow() }
    }

    private var appContext: Context? = null

    @JvmStatic
    @Synchronized
    fun isRinging(): Boolean = ringTrack != null

    /** Starts the incoming ring; a ring already playing goes on. */
    @JvmStatic
    @Synchronized
    fun startRing(context: Context): Boolean {
        if (ringTrack != null) return true
        val app = context.applicationContext
        appContext = app
        val audio = app.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return false
        val attributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        val track = try {
            loopingTrack(attributes, MainActivity.callRingtonePcm("incoming"), MainActivity.TONE_SAMPLE_RATE)
        } catch (error: Throwable) {
            Log.w(TAG, "ring track failed: ${error.message}")
            return false
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
                .setAudioAttributes(attributes)
                .setOnAudioFocusChangeListener(focusListener, handler)
                .build()
            if (audio.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
                ringFocus = request
            }
        }
        // A call of ours already holds the audio mode; leave it alone then.
        if (!RatspeakCallAudio.isActive()) {
            try {
                audio.mode = AudioManager.MODE_RINGTONE
                ringModeSet = true
            } catch (_: Throwable) {}
        }
        return try {
            track.play()
            ringTrack = track
            if (audio.ringerMode != AudioManager.RINGER_MODE_SILENT) vibrate(app)
            true
        } catch (error: Throwable) {
            Log.w(TAG, "ring play failed: ${error.message}")
            try { track.release() } catch (_: Throwable) {}
            releaseRing(audio)
            false
        }
    }

    /** Stops the incoming ring, if it plays. */
    @JvmStatic
    fun stopRing(context: Context) {
        appContext = context.applicationContext
        stopRingNow()
    }

    @Synchronized
    private fun stopRingNow() {
        val track = ringTrack
        ringTrack = null
        track?.let {
            try { it.stop() } catch (_: Throwable) {}
            try { it.release() } catch (_: Throwable) {}
        }
        val audio = appContext?.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
        releaseRing(audio)
    }

    private fun releaseRing(audio: AudioManager?) {
        try { ringVibrator?.cancel() } catch (_: Throwable) {}
        ringVibrator = null
        if (audio == null) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            (ringFocus as? AudioFocusRequest)?.let {
                try { audio.abandonAudioFocusRequest(it) } catch (_: Throwable) {}
            }
        }
        ringFocus = null
        if (ringModeSet && !RatspeakCallAudio.isActive()) {
            try { audio.mode = AudioManager.MODE_NORMAL } catch (_: Throwable) {}
        }
        ringModeSet = false
    }

    private fun vibrate(context: Context) {
        val vibrator = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            (context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager)?.defaultVibrator
        } else {
            @Suppress("DEPRECATION")
            context.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
        } ?: return
        if (!vibrator.hasVibrator()) return
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                vibrator.vibrate(
                    VibrationEffect.createWaveform(RING_VIBRATION, 0),
                    VibrationAttributes.createForUsage(VibrationAttributes.USAGE_RINGTONE),
                )
            } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                @Suppress("DEPRECATION")
                vibrator.vibrate(
                    VibrationEffect.createWaveform(RING_VIBRATION, 0),
                    AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                        .build(),
                )
            } else {
                @Suppress("DEPRECATION")
                vibrator.vibrate(RING_VIBRATION, 0)
            }
            ringVibrator = vibrator
        } catch (error: Throwable) {
            Log.w(TAG, "ring vibration failed: ${error.message}")
        }
    }

    /** Starts the SOS siren for a minute at most; a siren playing starts over. */
    @JvmStatic
    @Synchronized
    fun startSiren(context: Context): Boolean {
        stopSirenNow()
        appContext = context.applicationContext
        val attributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_ALARM)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        return try {
            val track = loopingTrack(attributes, sirenPcm(), SIREN_RATE)
            track.play()
            sirenTrack = track
            val stop = Runnable { stopSirenNow() }
            sirenStop = stop
            handler.postDelayed(stop, SIREN_MS)
            true
        } catch (error: Throwable) {
            Log.w(TAG, "siren failed: ${error.message}")
            false
        }
    }

    @JvmStatic
    fun stopSiren() = stopSirenNow()

    @Synchronized
    private fun stopSirenNow() {
        sirenStop?.let(handler::removeCallbacks)
        sirenStop = null
        val track = sirenTrack
        sirenTrack = null
        track?.let {
            try { it.stop() } catch (_: Throwable) {}
            try { it.release() } catch (_: Throwable) {}
        }
    }

    /** One second of the siren sos.js plays: a square wave, 960 Hz then 720 Hz. */
    private fun sirenPcm(): ByteArray {
        val samples = SIREN_RATE
        val bytes = ByteArray(samples * 2)
        var phase = 0.0
        for (i in 0 until samples) {
            val freq = if (i < samples / 2) SIREN_HIGH_HZ else SIREN_LOW_HZ
            phase += freq / SIREN_RATE
            if (phase >= 1.0) phase -= 1.0
            val value = (if (phase < 0.5) SIREN_GAIN else -SIREN_GAIN) * Short.MAX_VALUE
            val short = value.toInt()
            bytes[i * 2] = (short and 0xff).toByte()
            bytes[i * 2 + 1] = ((short shr 8) and 0xff).toByte()
        }
        return bytes
    }

    private fun loopingTrack(attributes: AudioAttributes, pcm: ByteArray, rate: Int): AudioTrack {
        val track = AudioTrack.Builder()
            .setAudioAttributes(attributes)
            .setAudioFormat(
                AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(rate)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                    .build()
            )
            .setTransferMode(AudioTrack.MODE_STATIC)
            .setBufferSizeInBytes(pcm.size)
            .build()
        if (track.write(pcm, 0, pcm.size) != pcm.size) {
            track.release()
            throw IllegalStateException("short write")
        }
        track.setLoopPoints(0, pcm.size / 2, -1)
        return track
    }
}
