package com.zenden.receiver

/**
 * Turns the phone's touch sequence into USB control records. It has no Android
 * dependencies so its decisions can be checked on a plain JVM.
 *
 * Native contacts keep their previous behavior: the first contact is held back
 * until it moves beyond the touch slop or becomes a press, and later contacts
 * are forwarded at once. When the host accepted gesture actions:
 *  - a second contact landing soon after a still pending first one is held back
 *    too. When both lift within the tap window and neither moved beyond the
 *    slop, one secondary click is sent at their midpoint. A pair that stops
 *    qualifying is forwarded as native contacts; a contact that already lifted
 *    is dropped instead of being replayed.
 *  - a long press of a single contact holds the primary button until it lifts.
 *
 * Times are the event timestamps, so a busy main thread cannot turn a quick tap
 * into a press. Positions are view pixels.
 */
internal class TouchGestures(private val slop: Float, private val output: Output) {
    interface Output {
        fun send(opcode: Int, x: Float = 0f, y: Float = 0f)
        fun inside(x: Float, y: Float): Boolean
        /** Asks for [expire] to run after [delayMillis]; replaces any earlier request. */
        fun schedule(delayMillis: Long)
        fun unschedule()
    }

    data class Pointer(val id: Int, val x: Float, val y: Float)

    private data class Start(val x: Float, val y: Float, val time: Long)

    /** Allows mouse actions once the host acknowledged the offer. */
    var actions = false
    /** The down time of the last contact forwarded on its own, for tap confirmation. */
    var forwardedDownTime = -1L
        private set

    private val ids = intArrayOf(-1, -1)
    private var pending: Start? = null
    private var pair: Start? = null
    private var lifted = -1
    private var held = false
    private var finished = false

    fun down(pointer: Pointer, time: Long) {
        cancel()
        finished = false
        if (!output.inside(pointer.x, pointer.y)) return
        ids[0] = pointer.id
        pending = Start(pointer.x, pointer.y, time)
    }

    fun pointerDown(pointer: Pointer, time: Long) {
        if (held || finished) return
        if (deferPair(pointer, time)) return
        flushPair()
        startPending()
        val slot = ids.indexOf(-1)
        if (slot >= 0 && output.inside(pointer.x, pointer.y)) {
            ids[slot] = pointer.id
            output.send(16 + slot, pointer.x, pointer.y)
        }
    }

    /** Checks a historical or current sample without forwarding it. */
    fun sample(pointers: List<Pointer>, time: Long) {
        if (held || finished) return
        if (pair != null) {
            if (pairBroken(pointers, time)) flushPair()
        } else {
            val first = pending ?: return
            val pointer = pointers.firstOrNull { it.id == ids[0] } ?: return
            if (beyondSlop(pointer, first)) startPending()
        }
    }

    fun move(pointers: List<Pointer>, time: Long) {
        if (finished) return
        if (held) {
            pointers.firstOrNull { it.id == ids[0] }?.let { output.send(AndroidUsbProtocol.PRIMARY_MOVE, it.x, it.y) }
            return
        }
        sample(pointers, time)
        for (slot in 0..1) {
            val pointer = pointers.firstOrNull { ids[slot] >= 0 && it.id == ids[slot] } ?: continue
            val deferred = if (slot == 0) pending != null else pair != null
            if (!deferred) output.send(18 + slot, pointer.x, pointer.y)
        }
    }

    /** [pointers] includes the lifting contact at its lift position. */
    fun lift(pointers: List<Pointer>, id: Int, time: Long) {
        if (finished) return
        val pointer = pointers.firstOrNull { it.id == id } ?: return
        if (held) {
            if (id == ids[0]) {
                output.send(AndroidUsbProtocol.PRIMARY_UP, pointer.x, pointer.y)
                reset()
                finished = true
            }
            return
        }
        sample(pointers, time)
        val slot = ids.indexOf(id)
        if (slot < 0) return
        if (pair != null) {
            if (lifted < 0) {
                lifted = slot
            } else {
                secondaryClick()
            }
            return
        }
        if (slot != 0 || pending == null) output.send(20 + slot, pointer.x, pointer.y)
        if (slot == 0) pending = null
        ids[slot] = -1
    }

    /** A long press of a single stationary contact. */
    fun longPress() {
        val first = pending ?: return
        if (!actions || pair != null || ids[1] >= 0) return startPending()
        pending = null
        forwardedDownTime = first.time
        held = true
        output.send(AndroidUsbProtocol.PRIMARY_DOWN, first.x, first.y)
    }

    /** The scheduled fallback for a pair that produced no further events. */
    fun expire(now: Long) {
        val second = pair ?: return
        val deadline = second.time + PAIR_TAP_MS + PAIR_EXPIRY_GRACE_MS
        if (now >= deadline) flushPair() else output.schedule(deadline - now)
    }

    fun cancel() {
        output.unschedule()
        if (held || (ids[1] >= 0 && pair == null) || (ids[0] >= 0 && pending == null)) {
            output.send(AndroidUsbProtocol.CANCEL_CONTACTS)
        }
        reset()
    }

    private fun reset() {
        output.unschedule()
        ids.fill(-1)
        pending = null
        pair = null
        lifted = -1
        held = false
    }

    private fun deferPair(pointer: Pointer, time: Long): Boolean {
        val first = pending ?: return false
        if (!actions || pair != null || ids[0] < 0 || ids[1] >= 0 ||
            time - first.time > PAIR_ARRIVAL_MS || !output.inside(pointer.x, pointer.y)) return false
        ids[1] = pointer.id
        pair = Start(pointer.x, pointer.y, time)
        lifted = -1
        // Only a fallback for a stationary pair without further events. Lifts
        // and moves are judged by their own timestamps.
        output.schedule(PAIR_TAP_MS + PAIR_EXPIRY_GRACE_MS)
        return true
    }

    private fun pairBroken(pointers: List<Pointer>, time: Long): Boolean {
        val second = pair ?: return false
        if (time - second.time > PAIR_TAP_MS) return true
        val starts = arrayOf(pending, second)
        for (slot in 0..1) {
            if (slot == lifted) continue
            val start = starts[slot] ?: continue
            val pointer = pointers.firstOrNull { ids[slot] >= 0 && it.id == ids[slot] } ?: continue
            if (beyondSlop(pointer, start)) return true
        }
        return false
    }

    /** Forwards a pair that no longer qualifies as native contacts. */
    private fun flushPair() {
        val second = pair ?: return
        output.unschedule()
        pair = null
        val gone = lifted
        lifted = -1
        if (gone == 0) {
            // The first contact already lifted: forward only the remaining one.
            pending?.let { forwardedDownTime = it.time }
            pending = null
            ids[0] = -1
        } else {
            startPending()
        }
        if (gone == 1) ids[1] = -1
        else if (ids[1] >= 0) output.send(17, second.x, second.y)
    }

    private fun secondaryClick() {
        val first = pending
        val second = pair
        reset()
        finished = true
        if (first == null || second == null) return
        forwardedDownTime = first.time
        val x = (first.x + second.x) / 2
        val y = (first.y + second.y) / 2
        if (output.inside(x, y)) output.send(AndroidUsbProtocol.SECONDARY_CLICK, x, y)
    }

    private fun startPending() {
        val first = pending ?: return
        pending = null
        if (!output.inside(first.x, first.y)) return
        forwardedDownTime = first.time
        output.send(16, first.x, first.y)
    }

    private fun beyondSlop(pointer: Pointer, start: Start): Boolean {
        val dx = pointer.x - start.x
        val dy = pointer.y - start.y
        return dx * dx + dy * dy > slop * slop
    }

    companion object {
        /** The second contact must land this soon after the first. */
        const val PAIR_ARRIVAL_MS = 200L
        /** Both contacts must lift this soon after the second one landed. */
        const val PAIR_TAP_MS = 300L
        /** Extra time before the fallback flush, for delayed input delivery. */
        const val PAIR_EXPIRY_GRACE_MS = 150L
    }
}
