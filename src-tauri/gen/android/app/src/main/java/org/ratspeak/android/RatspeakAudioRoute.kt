package org.ratspeak.android

import android.content.Context
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import androidx.annotation.RequiresApi

/**
 * This fork: the loud speaker or the earpiece for calls, Radio calls and
 * voice messages (crates/ratspeak-runtime/src/voice/route.rs).
 *
 * Headphones and Bluetooth headsets take the sound when connected; only a
 * forced speaker (the user switched to it while the sound played) goes past
 * them, until a headset is connected again. Rust asks [currentOutput] what
 * plays now, for the control's label.
 */
object RatspeakAudioRoute {
    private val handler = Handler(Looper.getMainLooper())

    /** "speaker", "earpiece", "headphones", "bluetooth", "other" or "". */
    @JvmStatic
    fun currentOutput(context: Context): String {
        // A call or a voice message plays through RatspeakVoiceAudio's track.
        val routed = RatspeakVoiceAudio.routedDeviceType()
        if (routed >= 0) return outputKey(routed)
        val manager = context.applicationContext.getSystemService(AudioManager::class.java)
            ?: return ""
        return try {
            if (manager.mode == AudioManager.MODE_IN_COMMUNICATION) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    manager.communicationDevice?.let { return outputKey(it.type) }
                }
                @Suppress("DEPRECATION")
                when {
                    manager.isSpeakerphoneOn -> "speaker"
                    manager.isBluetoothScoOn -> "bluetooth"
                    connectedAccessory(manager) != null -> "headphones"
                    else -> "earpiece"
                }
            } else {
                connectedAccessory(manager)?.let { outputKey(it.type) } ?: "speaker"
            }
        } catch (_: Throwable) {
            ""
        }
    }

    fun outputKey(type: Int): String = when (type) {
        AudioDeviceInfo.TYPE_BUILTIN_SPEAKER,
        AudioDeviceInfo.TYPE_BUILTIN_SPEAKER_SAFE -> "speaker"
        AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> "earpiece"
        AudioDeviceInfo.TYPE_WIRED_HEADSET,
        AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
        AudioDeviceInfo.TYPE_USB_HEADSET,
        AudioDeviceInfo.TYPE_LINE_ANALOG -> "headphones"
        AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
        AudioDeviceInfo.TYPE_BLUETOOTH_A2DP,
        AudioDeviceInfo.TYPE_BLE_HEADSET,
        AudioDeviceInfo.TYPE_BLE_SPEAKER,
        AudioDeviceInfo.TYPE_HEARING_AID -> "bluetooth"
        else -> "other"
    }

    /** Headphones and headsets: they take the sound unless the speaker is forced. */
    fun isAccessory(type: Int): Boolean = when (outputKey(type)) {
        "headphones", "bluetooth" -> true
        else -> false
    }

    private fun connectedAccessory(manager: AudioManager): AudioDeviceInfo? =
        try {
            manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS).firstOrNull { isAccessory(it.type) }
        } catch (_: Throwable) {
            null
        }

    /**
     * Routes communication audio (MODE_IN_COMMUNICATION): a headset, else
     * the earpiece or the speaker; a forced speaker goes past the headset.
     */
    fun applyCommunicationRoute(
        manager: AudioManager,
        preferEarpiece: Boolean,
        forceSpeaker: Boolean,
    ): Boolean {
        return try {
            manager.mode = AudioManager.MODE_IN_COMMUNICATION
            val speakerphone = !preferEarpiece &&
                (forceSpeaker || connectedAccessory(manager) == null)
            @Suppress("DEPRECATION")
            manager.isSpeakerphoneOn = speakerphone
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return true
            val selected = selectCommunicationDevice(manager, preferEarpiece, forceSpeaker)
            if (selected == null) {
                manager.clearCommunicationDevice()
                return true
            }
            val current = manager.communicationDevice
            if (current != null && current.type != selected.type) manager.clearCommunicationDevice()
            if (!manager.setCommunicationDevice(selected)) {
                @Suppress("DEPRECATION")
                manager.isSpeakerphoneOn = speakerphone
            }
            true
        } catch (_: Throwable) {
            false
        }
    }

    @RequiresApi(Build.VERSION_CODES.S)
    fun selectCommunicationDevice(
        manager: AudioManager,
        preferEarpiece: Boolean,
        forceSpeaker: Boolean,
    ): AudioDeviceInfo? {
        val devices = try { manager.availableCommunicationDevices } catch (_: Throwable) { return null }
        if (!preferEarpiece && forceSpeaker) {
            devices.firstOrNull { it.isSink && it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }
                ?.let { return it }
        }
        devices.firstOrNull { device ->
            device.isSink && when (device.type) {
                AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
                AudioDeviceInfo.TYPE_BLE_HEADSET,
                AudioDeviceInfo.TYPE_USB_HEADSET,
                AudioDeviceInfo.TYPE_WIRED_HEADSET,
                AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> true
                else -> false
            }
        }?.let { return it }
        val builtIn = if (preferEarpiece) {
            AudioDeviceInfo.TYPE_BUILTIN_EARPIECE
        } else {
            AudioDeviceInfo.TYPE_BUILTIN_SPEAKER
        }
        return devices.firstOrNull { it.isSink && it.type == builtIn }
            ?: devices.firstOrNull { it.isSink && it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER }
    }

    /** Undoes [applyCommunicationRoute]'s device choice; the caller restores the mode. */
    fun clearCommunicationRoute(manager: AudioManager) {
        @Suppress("DEPRECATION")
        try { manager.isSpeakerphoneOn = false } catch (_: Throwable) {}
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            try { manager.clearCommunicationDevice() } catch (_: Throwable) {}
        }
    }

    /**
     * Watches headphones coming and going while sound plays, so it never
     * stays on a device that left and a newly connected headset takes it.
     * [onChange] runs on the main thread with whether a new headset came.
     */
    class DeviceWatch(
        private val manager: AudioManager,
        private val onChange: (headsetAdded: Boolean) -> Unit,
    ) {
        private val known = HashSet<Int>()
        private var primed = false
        private val callback = object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(addedDevices: Array<out AudioDeviceInfo>) {
                val outputs = addedDevices.filter { it.isSink }
                val fresh = outputs.filter { isAccessory(it.type) && known.add(it.id) }
                // Registering reports the devices already there: not a change.
                if (!primed) {
                    primed = true
                    return
                }
                if (outputs.isNotEmpty()) onChange(fresh.isNotEmpty())
            }

            override fun onAudioDevicesRemoved(removedDevices: Array<out AudioDeviceInfo>) {
                val outputs = removedDevices.filter { it.isSink }
                outputs.forEach { known.remove(it.id) }
                if (outputs.isNotEmpty()) onChange(false)
            }
        }

        fun start() {
            try {
                manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS)
                    .filter { isAccessory(it.type) }
                    .forEach { known.add(it.id) }
                manager.registerAudioDeviceCallback(callback, handler)
            } catch (_: Throwable) {}
        }

        fun stop() {
            try { manager.unregisterAudioDeviceCallback(callback) } catch (_: Throwable) {}
        }
    }
}
