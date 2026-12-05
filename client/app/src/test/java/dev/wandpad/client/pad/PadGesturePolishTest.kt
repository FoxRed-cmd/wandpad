package dev.wandpad.client.pad

import dev.wandpad.client.protocol.MouseButton
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * #16 gesture polish: inertia, pinch, double-tap drag, palm and edge rejection,
 * density normalisation and sensitivity. These feed the same frame shape the
 * View produces (including a non-empty final-up frame).
 */
class PadGesturePolishTest {
    private fun point(id: Int, x: Float, y: Float, touchMajor: Float = 0f) =
        PadPoint(id, x, y, touchMajor)

    private fun frame(timeMs: Long, vararg points: PadPoint) =
        PadFrame(timeMs, points.toList())

    private fun PadGesture.downOne(timeMs: Long, x: Float = 100f, y: Float = 100f) =
        onDown(frame(timeMs, point(0, x, y)))

    private fun PadGesture.secondFinger(timeMs: Long, x: Float = 200f, y: Float = 100f) =
        onDown(frame(timeMs, point(0, 100f, 100f), point(1, x, y)))

    private fun PadGesture.oneFingerMove(timeMs: Long, x: Float, y: Float = 100f) =
        onMove(listOf(frame(timeMs, point(0, x, y))))

    private fun PadGesture.twoFingerMove(
        timeMs: Long,
        x0: Float,
        y0: Float,
        x1: Float,
        y1: Float,
    ) = onMove(listOf(frame(timeMs, point(0, x0, y0), point(1, x1, y1))))

    private fun PadGesture.pointerUp(timeMs: Long, vararg points: PadPoint) =
        onUp(frame(timeMs, *points), final = false)

    private fun PadGesture.finalUp(timeMs: Long, vararg points: PadPoint) =
        onUp(frame(timeMs, *points), final = true)

    private fun List<PadCommand>.scrolls() = filterIsInstance<PadCommand.Scroll>()

    private fun List<PadCommand>.keys() = filterIsInstance<PadCommand.Key>()

    private fun List<PadCommand>.buttons() = filterIsInstance<PadCommand.Button>()

    private fun List<PadCommand>.moves() = filterIsInstance<PadCommand.Move>()

    private fun PadGesture.tap(timeMs: Long): List<PadCommand> {
        downOne(timeMs)
        return finalUp(timeMs + 100, point(0, 101f, 100f))
    }

    // ----- Inertia -------------------------------------------------------

    @Test
    fun aFastScrollKeepsGlidingAfterPointerUpThenStopsCleanly() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)

        val end = pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        assertTrue("a fast flick should start inertia", pad.hasInertia)
        assertTrue("the scroll must not finish before inertia", end.scrolls().none { it.finish })

        val first = pad.onInertiaTick(40).scrolls().single()
        assertFalse(first.finish)
        assertTrue("inertia should continue downward, got ${first.dy}", first.dy > 0f)

        val second = pad.onInertiaTick(50).scrolls().single()
        assertTrue(
            "inertia should decay, got ${first.dy} then ${second.dy}",
            second.dy < first.dy,
        )

        var finishCount = 0
        var time = 50L
        while (pad.hasInertia && time < 10_000L) {
            time += 16
            for (command in pad.onInertiaTick(time)) {
                if (command is PadCommand.Scroll && command.finish) {
                    finishCount++
                }
            }
        }

        assertFalse(pad.hasInertia)
        assertEquals("inertia must finish exactly once", 1, finishCount)
        assertEquals(emptyList<PadCommand>(), pad.onInertiaTick(time + 16))
    }

    @Test
    fun theFinalUpAfterPointerUpDoesNotFinishOrClickTheGlide() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)
        pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        assertTrue(pad.hasInertia)

        val final = pad.finalUp(35, point(0, 100f, 140f))
        assertTrue("final up must not stop or click an inertial glide", final.isEmpty())
        assertTrue(pad.hasInertia)

        assertTrue(pad.onInertiaTick(45).scrolls().any { !it.finish })
    }

    @Test
    fun aNewTouchStopsInertiaBeforeItStarts() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)
        pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        assertTrue(pad.hasInertia)

        val stopped = pad.downOne(200, x = 300f)
        val finish = stopped.scrolls().single()
        assertTrue(finish.finish)
        assertFalse(pad.hasInertia)
        assertEquals(emptyList<PadCommand>(), pad.onInertiaTick(216))
    }

    @Test
    fun aSlowScrollDoesNotGlideAndFinishesAtRelease() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        // 20 dp over 400 ms is well below the flick threshold.
        pad.twoFingerMove(205, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(405, 100f, 130f, 200f, 130f)

        val end = pad.pointerUp(420, point(0, 100f, 130f), point(1, 200f, 130f))
        assertFalse(pad.hasInertia)
        assertTrue(end.scrolls().single().finish)
    }

    @Test
    fun inertiaCanBeDisabled() {
        val pad = PadGesture(inertiaEnabled = false)

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)

        val end = pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        assertFalse(pad.hasInertia)
        assertTrue(end.scrolls().single().finish)
        assertEquals(emptyList<PadCommand>(), pad.onInertiaTick(40))
    }

    @Test
    fun cancellingInertiaFinishesItExactlyOnce() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)
        pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))

        val cancelled = pad.onCancel().scrolls().single()
        assertTrue(cancelled.finish)
        assertFalse(pad.hasInertia)
        assertEquals(emptyList<PadCommand>(), pad.onInertiaTick(40))
        assertEquals(emptyList<PadCommand>(), pad.onCancel())
    }

    // ----- Pinch ---------------------------------------------------------

    @Test
    fun spreadingTwoFingersHoldsCtrlAndWheelsUp() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        val commands = pad.twoFingerMove(15, 90f, 100f, 210f, 100f)

        val keys = commands.keys()
        assertEquals(listOf(PadCommand.Key(PadGesture.KEY_LEFTCTRL, down = true)), keys)
        val scroll = commands.scrolls().single()
        assertFalse(scroll.finish)
        assertTrue("spreading zooms in, i.e. Ctrl+wheel up, got ${scroll.dy}", scroll.dy < 0f)
    }

    @Test
    fun pinchingTogetherWheelsDown() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        val commands = pad.twoFingerMove(15, 110f, 100f, 190f, 100f)

        assertEquals(
            listOf(PadCommand.Key(PadGesture.KEY_LEFTCTRL, down = true)),
            commands.keys(),
        )
        assertTrue(commands.scrolls().single().dy > 0f)
    }

    @Test
    fun aPinchReleasesCtrlExactlyOnceWhenItEnds() {
        val pad = PadGesture()
        val all = mutableListOf<PadCommand>()

        all += pad.downOne(0)
        all += pad.secondFinger(5)
        all += pad.twoFingerMove(15, 90f, 100f, 210f, 100f)
        all += pad.twoFingerMove(25, 80f, 100f, 220f, 100f)
        all += pad.pointerUp(30, point(0, 80f, 100f), point(1, 220f, 100f))
        all += pad.finalUp(40, point(0, 80f, 100f))

        assertEquals(1, all.keys().count { it.code == PadGesture.KEY_LEFTCTRL && it.down })
        assertEquals(1, all.keys().count { it.code == PadGesture.KEY_LEFTCTRL && !it.down })
        // The release comes after the scroll finish.
        val finishIndex = all.indexOfFirst { it is PadCommand.Scroll && it.finish }
        val releaseIndex = all.indexOfLast { it is PadCommand.Key && !it.down }
        assertTrue("finish must precede the Ctrl release", finishIndex in 0 until releaseIndex)
        // A pinch is not a click.
        assertTrue(all.buttons().isEmpty())
    }

    @Test
    fun aPinchStartedByMovingApartIsNotAlsoScrolledByCentroidMotion() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 90f, 120f, 210f, 120f)
        val commands = pad.twoFingerMove(25, 80f, 160f, 220f, 160f)

        assertTrue(commands.keys().none { it.down })
        val scroll = commands.scrolls().single()
        assertEquals(0f, scroll.dx, 0.001f)
        assertTrue(scroll.dy < 0f)
    }

    @Test
    fun cancellingAPinchReleasesCtrl() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 90f, 100f, 210f, 100f)

        val cancelled = pad.onCancel()
        assertEquals(
            listOf(PadCommand.Key(PadGesture.KEY_LEFTCTRL, down = false)),
            cancelled.keys(),
        )
        assertTrue(cancelled.scrolls().single().finish)
        assertTrue(pad.tap(200).buttons().isNotEmpty())
    }

    // ----- Double-tap drag ----------------------------------------------

    @Test
    fun doubleTapThenMoveDragsWithOnePressAndOneRelease() {
        val pad = PadGesture()

        assertEquals(listOf(true, false), pad.tap(0).buttons().map { it.down })

        val secondDown = pad.downOne(200, x = 101f)
        assertTrue("the double tap must not press until it moves", secondDown.buttons().isEmpty())
        assertEquals(emptyList<PadCommand>(), pad.oneFingerMove(220, x = 102f))

        pad.oneFingerMove(240, x = 130f)
        val held = pad.oneFingerMove(260, x = 150f).buttons()
        assertTrue("drag keeps the button down or emits no duplicate", held.isEmpty())

        val released = pad.finalUp(300, point(0, 150f, 100f)).buttons()
        assertEquals(listOf(PadCommand.Button(MouseButton.LEFT, down = false)), released)
    }

    @Test
    fun aDoubleTapWithoutMovementIsStillJustAClick() {
        val pad = PadGesture()

        pad.tap(0)
        pad.downOne(200, x = 101f)
        val commands = pad.finalUp(300, point(0, 101f, 100f))

        assertEquals(
            listOf(
                PadCommand.Button(MouseButton.LEFT, down = true),
                PadCommand.Button(MouseButton.LEFT, down = false),
            ),
            commands.buttons(),
        )
    }

    @Test
    fun cancellingADoubleTapDragReleasesTheButtonAndNothingStaysStuck() {
        val pad = PadGesture()

        pad.tap(0)
        pad.downOne(200, x = 101f)
        val pressed = pad.oneFingerMove(240, x = 130f).buttons()
        assertEquals(listOf(PadCommand.Button(MouseButton.LEFT, down = true)), pressed)

        val cancelled = pad.onCancel().buttons()
        assertEquals(listOf(PadCommand.Button(MouseButton.LEFT, down = false)), cancelled)
        assertEquals(emptyList<PadCommand>(), pad.onCancel())

        // A fresh tap must click cleanly with no held button left behind.
        assertEquals(
            listOf(
                PadCommand.Button(MouseButton.LEFT, down = true),
                PadCommand.Button(MouseButton.LEFT, down = false),
            ),
            pad.tap(600).buttons(),
        )
    }

    @Test
    fun aDoubleTapDragSuppressesTheClickAtRelease() {
        val pad = PadGesture()

        pad.tap(0)
        pad.downOne(200, x = 101f)
        pad.oneFingerMove(240, x = 130f)
        val release = pad.finalUp(280, point(0, 130f, 100f))

        assertEquals(
            listOf(PadCommand.Button(MouseButton.LEFT, down = false)),
            release.buttons(),
        )
    }

    // ----- Palm rejection -----------------------------------------------

    @Test
    fun aGestureThatStartsWithAPalmNeverClicks() {
        val pad = PadGesture(palmThresholdDp = 48f, density = 1f)

        assertEquals(
            emptyList<PadCommand>(),
            pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 120f))),
        )
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(100, point(0, 100f, 100f, touchMajor = 120f)),
        )
    }

    @Test
    fun aPalmTouchingWithAFingerRejectsTheWholeStart() {
        val pad = PadGesture(palmThresholdDp = 48f, density = 1f)

        val commands = pad.onDown(
            frame(
                0,
                point(0, 100f, 100f, touchMajor = 8f),
                point(1, 300f, 300f, touchMajor = 200f),
            ),
        )
        assertTrue(commands.isEmpty())
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(100, point(0, 100f, 100f, touchMajor = 8f)),
        )
    }

    @Test
    fun aFingerBelowThePalmThresholdStillTaps() {
        val pad = PadGesture(palmThresholdDp = 48f, density = 1f)

        pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 30f)))
        val commands = pad.finalUp(100, point(0, 101f, 100f, touchMajor = 30f))

        assertEquals(
            listOf(
                PadCommand.Button(MouseButton.LEFT, down = true),
                PadCommand.Button(MouseButton.LEFT, down = false),
            ),
            commands.buttons(),
        )
    }

    @Test
    fun thePalmThresholdScalesWithDensity() {
        // 60 px is a finger at 2x density (30 dp), but below a 48 dp palm
        // threshold only because the threshold is density-aware.
        val pad = PadGesture(palmThresholdDp = 48f, density = 2f)
        pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 60f)))
        val commands = pad.finalUp(100, point(0, 101f, 100f, touchMajor = 60f))
        assertEquals(2, commands.buttons().size)
    }

    // ----- Edge dead zones ----------------------------------------------

    private fun edgePad() = PadGesture(edgeMarginDp = 24f).also {
        it.setViewport(widthPx = 1000f, heightPx = 600f)
    }

    @Test
    fun aTouchThatStartsInTheLeftEdgeZoneIsIgnored() {
        val pad = edgePad()
        assertEquals(emptyList<PadCommand>(), pad.downOne(0, x = 10f))
        assertEquals(emptyList<PadCommand>(), pad.finalUp(100, point(0, 10f, 100f)))
    }

    @Test
    fun aTouchThatStartsInTheRightEdgeZoneIsIgnored() {
        val pad = edgePad()
        assertEquals(emptyList<PadCommand>(), pad.downOne(0, x = 995f))
        assertEquals(emptyList<PadCommand>(), pad.finalUp(100, point(0, 995f, 100f)))
    }

    @Test
    fun aTouchAwayFromTheEdgesStillTaps() {
        val pad = edgePad()
        pad.downOne(0, x = 500f)
        val commands = pad.finalUp(100, point(0, 501f, 100f))
        assertEquals(2, commands.buttons().size)
    }

    @Test
    fun twoFingerVerticalScrollingStillWorksAwayFromTheEdges() {
        val pad = edgePad()
        pad.downOne(0, x = 500f)
        pad.onDown(frame(5, point(0, 500f, 100f), point(1, 600f, 100f)))
        pad.twoFingerMove(15, 500f, 120f, 600f, 120f)
        val commands = pad.twoFingerMove(25, 500f, 160f, 600f, 160f)

        assertTrue(commands.scrolls().any { it.dy > 0f })
    }

    @Test
    fun aGestureStartedInTheMiddleMayMoveThroughAnEdgeZone() {
        val pad = edgePad()
        pad.downOne(0, x = 500f)
        pad.onDown(frame(5, point(0, 500f, 100f), point(1, 600f, 100f)))
        pad.twoFingerMove(15, 500f, 110f, 600f, 110f)
        val commands = pad.twoFingerMove(25, 5f, 140f, 105f, 140f)

        assertTrue(commands.scrolls().isNotEmpty())
    }

    // ----- Density normalisation and sensitivity -----------------------

    @Test
    fun scrollNotchesDoNotDependOnPixelDensity() {
        val normal = PadGesture(notchDp = 40f, density = 1f)
        normal.downOne(0)
        normal.secondFinger(5)
        normal.twoFingerMove(15, 100f, 100f, 200f, 100f)
        val normalScroll = normal.twoFingerMove(25, 100f, 140f, 200f, 140f)
            .scrolls().single()

        val dense = PadGesture(notchDp = 40f, density = 2f)
        dense.downOne(0)
        dense.secondFinger(5)
        dense.twoFingerMove(15, 100f, 100f, 200f, 100f)
        val denseScroll = dense.twoFingerMove(25, 100f, 180f, 200f, 180f)
            .scrolls().single()

        assertEquals(normalScroll.dy, denseScroll.dy, 0.01f)
        assertEquals(1f, normalScroll.dy, 0.01f)
    }

    @Test
    fun pointerGainUsesDensityIndependentSpeed() {
        // 40 dp of travel in 200 ms on both: same physical speed, so the gain
        // (and therefore the emitted dp) must match.
        val normal = PadGesture(density = 1f)
        normal.downOne(0, x = 0f)
        normal.oneFingerMove(10, x = 10f)
        val normalMove = normal.oneFingerMove(200, x = 40f).moves().single()

        val dense = PadGesture(density = 2f)
        dense.downOne(0, x = 0f)
        dense.oneFingerMove(10, x = 20f)
        val denseMove = dense.oneFingerMove(200, x = 80f).moves().single()

        assertEquals(normalMove.dx, denseMove.dx, 0.05f)
    }

    @Test
    fun sensitivityScalesPointerMotion() {
        val base = PadGesture()
        base.downOne(0, x = 0f)
        base.oneFingerMove(10, x = 10f)
        val baseMove = base.oneFingerMove(20, x = 40f).moves().single()

        val fast = PadGesture(sensitivity = 2f)
        fast.downOne(0, x = 0f)
        fast.oneFingerMove(10, x = 10f)
        val fastMove = fast.oneFingerMove(20, x = 40f).moves().single()

        assertEquals(baseMove.dx * 2f, fastMove.dx, 0.01f)
    }
}
