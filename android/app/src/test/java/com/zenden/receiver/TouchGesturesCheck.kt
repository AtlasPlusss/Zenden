package com.zenden.receiver

// Dependency-free regression checks for TouchGestures. The project has no test
// framework, so this is a plain program that exits with status 1 on failure.
// Compile TouchGestures.kt, AndroidUsbProtocol.kt and this file with the Kotlin
// compiler Gradle already caches, then run the main class, for example:
//   java -cp <kotlin-compiler-embeddable, kotlin-stdlib, kotlin-script-runtime,
//     kotlin-reflect, kotlin-daemon-embeddable, kotlinx-coroutines-core-jvm,
//     annotations jars> org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -no-stdlib
//     -classpath <kotlin-stdlib jar> -d <out> <the three files>
//   java -cp <out>;<kotlin-stdlib jar> com.zenden.receiver.TouchGesturesCheckKt

private class Recorder : TouchGestures.Output {
    val records = mutableListOf<String>()
    var scheduled: Long? = null
    override fun send(opcode: Int, x: Float, y: Float) {
        records += if (opcode == AndroidUsbProtocol.CANCEL_CONTACTS) "$opcode" else "$opcode@${x.toInt()},${y.toInt()}"
    }
    override fun inside(x: Float, y: Float) = x in 0f..999f && y in 0f..999f
    override fun schedule(delayMillis: Long) { scheduled = delayMillis }
    override fun unschedule() { scheduled = null }
}

private fun p(id: Int, x: Int, y: Int) = TouchGestures.Pointer(id, x.toFloat(), y.toFloat())

private class Case(actions: Boolean = true) {
    val out = Recorder()
    val g = TouchGestures(10f, out).also { it.actions = actions }
    fun pair(at: Long = 50) {
        g.down(p(0, 100, 100), 0)
        g.pointerDown(p(1, 200, 100), at)
    }
}

private var failures = 0

private fun check(name: String, actual: List<String>, expected: List<String>) {
    if (actual == expected) println("ok   $name")
    else { failures++; println("FAIL $name\n     expected $expected\n     actual   $actual") }
}

fun main() {
    Case().apply {
        pair()
        g.lift(listOf(p(0, 102, 101), p(1, 201, 100)), 0, 150)
        g.lift(listOf(p(1, 201, 100)), 1, 180)
        check("quick two-finger tap sends one secondary click", out.records, listOf("25@150,100"))
        g.move(listOf(p(1, 400, 400)), 190)
        check("the rest of a completed tap is ignored", out.records, listOf("25@150,100"))
    }
    Case().apply {
        pair()
        g.lift(listOf(p(0, 100, 100), p(1, 200, 100)), 0, 150)
        check("a first lift alone sends nothing", out.records, emptyList())
        g.move(listOf(p(1, 260, 100)), 170)
        g.lift(listOf(p(1, 270, 100)), 1, 220)
        check("a remaining contact that drags becomes one native contact",
            out.records, listOf("17@200,100", "19@260,100", "21@270,100"))
    }
    Case().apply {
        pair()
        g.lift(listOf(p(0, 100, 100), p(1, 200, 100)), 0, 150)
        g.lift(listOf(p(1, 200, 100)), 1, 600)
        check("a remaining contact held past the window is a native contact, not a click",
            out.records, listOf("17@200,100", "21@200,100"))
    }
    Case().apply {
        pair()
        g.lift(listOf(p(0, 140, 100), p(1, 200, 100)), 0, 150)
        g.lift(listOf(p(1, 200, 100)), 1, 170)
        check("lift coordinates beyond the slop cancel the tap",
            out.records, listOf("16@100,100", "17@200,100", "20@140,100", "21@200,100"))
    }
    Case().apply {
        pair()
        g.move(listOf(p(0, 80, 100), p(1, 230, 100)), 90)
        g.move(listOf(p(0, 60, 100), p(1, 260, 100)), 110)
        g.lift(listOf(p(0, 60, 100), p(1, 260, 100)), 0, 130)
        g.lift(listOf(p(1, 260, 100)), 1, 140)
        check("a fast pinch stays native", out.records, listOf(
            "16@100,100", "17@200,100", "18@80,100", "19@230,100", "18@60,100", "19@260,100",
            "20@60,100", "21@260,100"))
    }
    Case().apply {
        pair()
        g.sample(listOf(p(0, 100, 100), p(1, 200, 125)), 70)
        check("a batched historical sample beyond the slop flushes the pair",
            out.records, listOf("16@100,100", "17@200,100"))
    }
    Case().apply {
        pair()
        g.expire(50 + 300)
        check("a fallback timer inside the grace period only reschedules", out.records, emptyList())
        check("the fallback is rescheduled to the grace deadline",
            listOf(out.scheduled.toString()), listOf("150"))
        g.lift(listOf(p(0, 100, 100), p(1, 200, 100)), 0, 200)
        g.lift(listOf(p(1, 200, 100)), 1, 220)
        check("late-delivered lifts with timely timestamps still click", out.records, listOf("25@150,100"))
    }
    Case().apply {
        pair()
        g.expire(50 + 300 + 150)
        g.lift(listOf(p(0, 100, 100), p(1, 200, 100)), 0, 520)
        g.lift(listOf(p(1, 200, 100)), 1, 530)
        check("a stationary pair without events becomes native after the grace",
            out.records, listOf("16@100,100", "17@200,100", "20@100,100", "21@200,100"))
    }
    Case().apply {
        pair(at = 260)
        check("a late second contact is native at once", out.records, listOf("16@100,100", "17@200,100"))
    }
    Case(actions = false).apply {
        pair()
        g.lift(listOf(p(0, 100, 100), p(1, 200, 100)), 0, 100)
        check("hosts without actions keep immediate native contacts",
            out.records, listOf("16@100,100", "17@200,100", "20@100,100"))
    }
    Case().apply {
        pair()
        g.cancel()
        check("cancelling a deferred pair sends nothing", out.records, emptyList())
        check("cancelling a deferred pair clears the fallback", listOf(out.scheduled.toString()), listOf("null"))
    }
    Case().apply {
        g.down(p(0, 100, 100), 0)
        g.longPress()
        g.pointerDown(p(1, 300, 300), 600)
        g.move(listOf(p(0, 150, 120), p(1, 300, 300)), 700)
        g.lift(listOf(p(0, 150, 120), p(1, 300, 300)), 0, 800)
        g.lift(listOf(p(1, 300, 300)), 1, 900)
        check("a hold drags and lifts the primary button once",
            out.records, listOf("26@100,100", "27@150,120", "28@150,120"))
    }
    Case().apply {
        g.down(p(0, 100, 100), 0)
        g.longPress()
        g.cancel()
        check("cancelling a hold releases it", out.records, listOf("26@100,100", "22"))
    }
    Case().apply {
        g.down(p(0, 100, 100), 0)
        g.lift(listOf(p(0, 100, 100)), 0, 80)
        check("a single tap is left to tap confirmation", out.records, emptyList())
        g.down(p(0, 100, 100), 200)
        g.move(listOf(p(0, 130, 100)), 230)
        g.lift(listOf(p(0, 140, 100)), 0, 260)
        check("a drag starts immediately after the slop", out.records,
            listOf("16@100,100", "18@130,100", "20@140,100"))
    }
    Case(actions = false).apply {
        g.down(p(0, 100, 100), 0)
        g.longPress()
        check("without actions a long press starts a native contact", out.records, listOf("16@100,100"))
    }
    if (failures > 0) {
        println("$failures gesture checks failed")
        kotlin.system.exitProcess(1)
    }
    println("All gesture checks passed")
}
