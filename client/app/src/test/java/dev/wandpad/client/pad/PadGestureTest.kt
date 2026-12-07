package dev.wandpad.client.pad

import dev.wandpad.client.protocol.MouseButton
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The pure part of the Pad: touch frames in, Commands out.
 *
 * These tests feed the same shape the View produces: historical move samples,
 * and an up frame that still contains the pointer(s) the real `MotionEvent`
 * carries. In particular the *final* up frame is never empty, so tests cannot
 * rely on a frame shape the app can never produce.
 */
class PadGestureTest {
    private fun point(id: Int, x: Float, y: Float) = PadPoint(id, x, y)

    private fun frame(timeMs: Long, vararg points: PadPoint) =
        PadFrame(timeMs, points.toList())

    private fun click(button: MouseButton) = listOf(
        PadCommand.Button(button, down = true),
        PadCommand.Button(button, down = false),
    )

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

    /** An `ACTION_POINTER_UP`: other pointers are still in the frame. */
    private fun PadGesture.pointerUp(timeMs: Long, vararg points: PadPoint) =
        onUp(frame(timeMs, *points), final = false)

    /** An `ACTION_UP`: the frame still contains the last pointer. */
    private fun PadGesture.finalUp(timeMs: Long, vararg points: PadPoint) =
        onUp(frame(timeMs, *points), final = true)

    private fun PadGesture.tap(timeMs: Long): List<PadCommand> {
        downOne(timeMs)
        return finalUp(timeMs + 120, point(0, 101f, 100f))
    }

    @Test
    fun tappingOneFingerClicksLeft() {
        val pad = PadGesture()

        assertEquals(emptyList<PadCommand>(), pad.downOne(0))
        val commands = pad.finalUp(120, point(0, 101f, 100f))

        assertEquals(click(MouseButton.LEFT), commands)
    }

    @Test
    fun tappingTwoFingersClicksRightExactlyOnce() {
        val pad = PadGesture()

        pad.downOne(0)
        assertEquals(emptyList<PadCommand>(), pad.secondFinger(10))
        val commands = pad.pointerUp(120, point(0, 100f, 100f), point(1, 200f, 100f))

        assertEquals(click(MouseButton.RIGHT), commands)
        // The last finger's ACTION_UP still carries a pointer but must not
        // emit a second click.
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(150, point(0, 100f, 100f)),
        )
    }

    @Test
    fun draggingOneFingerEmitsMotionAndSuppressesTheClick() {
        val pad = PadGesture()

        pad.downOne(0)
        assertEquals(emptyList<PadCommand>(), pad.oneFingerMove(10, 104f))

        val crossed = pad.oneFingerMove(20, 130f)
        assertEquals(1, crossed.size)
        val move = crossed.single() as PadCommand.Move
        assertTrue("rightward drag moves right, got ${move.dx}", move.dx > 0f)
        assertEquals(0f, move.dy, 0.001f)

        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(100, point(0, 130f, 100f)),
        )
    }

    @Test
    fun draggingTwoFingersScrollsWithTheFingerAndDoesNotClick() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        assertEquals(
            emptyList<PadCommand>(),
            pad.twoFingerMove(15, 100f, 110f, 200f, 110f),
        )

        val commands = pad.twoFingerMove(25, 100f, 130f, 200f, 130f)
        val scroll = commands.single() as PadCommand.Scroll
        assertTrue("finger down scrolls down, got ${scroll.dy}", scroll.dy > 0f)
        assertEquals(0f, scroll.dx, 0.001f)
        assertFalse(scroll.finish)
        assertTrue(commands.none { it is PadCommand.Button })
    }

    @Test
    fun horizontalTwoFingerDragKeepsTheSign() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 115f, 100f, 215f, 100f)
        val right = pad.twoFingerMove(25, 140f, 100f, 240f, 100f)
            .single() as PadCommand.Scroll
        assertTrue("finger right scrolls right, got ${right.dx}", right.dx > 0f)
    }

    @Test
    fun anInvertedPadScrollsAgainstTheFinger() {
        val pad = PadGesture(inertiaEnabled = false)
        pad.invertScroll = true

        pad.downOne(0)
        pad.secondFinger(5)
        val scroll = pad.twoFingerMove(15, 120f, 130f, 220f, 130f)
            .single() as PadCommand.Scroll

        assertTrue("inverted, finger down scrolls up, got ${scroll.dy}", scroll.dy < 0f)
        assertTrue("inverted, finger right scrolls left, got ${scroll.dx}", scroll.dx < 0f)
        assertFalse(scroll.finish)
    }

    @Test
    fun theInversionDoesNotFlipAPinch() {
        val pad = PadGesture()
        pad.invertScroll = true

        pad.downOne(0)
        pad.secondFinger(5)
        val scroll = pad.twoFingerMove(15, 90f, 100f, 210f, 100f)
            .filterIsInstance<PadCommand.Scroll>()
            .single()

        assertTrue("spreading still zooms in, got ${scroll.dy}", scroll.dy < 0f)
    }

    @Test
    fun anInvertedPadGlidesAgainstTheFinger() {
        val pad = PadGesture()
        pad.invertScroll = true

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)
        pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        assertTrue("a fast flick should start inertia", pad.hasInertia)

        val glide = pad.onInertiaTick(40)
            .filterIsInstance<PadCommand.Scroll>()
            .single()
        assertTrue("inverted inertia keeps the flipped direction, got ${glide.dy}", glide.dy < 0f)
    }

    @Test
    fun aScrollGestureEndsWithFinish() {
        // Inertia is a separate continuation; with it off the M0 contract is
        // unchanged: pointer-up finishes the scroll.
        val pad = PadGesture(inertiaEnabled = false)

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 120f, 200f, 120f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)

        val end = pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        val finish = end.filterIsInstance<PadCommand.Scroll>().single()
        assertTrue(finish.finish)
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(40, point(0, 100f, 140f)),
        )
    }

    @Test
    fun historicalSamplesAreAllAppliedInOrder() {
        val pad = PadGesture()

        pad.downOne(0)
        val commands = pad.onMove(
            listOf(
                frame(10, point(0, 106f, 100f)),
                frame(20, point(0, 114f, 100f)),
                frame(30, point(0, 124f, 100f)),
                frame(40, point(0, 136f, 100f)),
            ),
        )

        val moves = commands.filterIsInstance<PadCommand.Move>()
        assertTrue("expected motion from the historical batch", moves.isNotEmpty())
        assertTrue(moves.all { it.dx > 0f })
        val total = moves.sumOf { it.dx.toDouble() }
        assertTrue("history moved right, got $total", total > 0.0)
    }

    @Test
    fun tappingThreeFingersClicksMiddleExactlyOnce() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        assertEquals(
            emptyList<PadCommand>(),
            pad.onDown(
                frame(10, point(0, 100f, 100f), point(1, 200f, 100f), point(2, 300f, 100f)),
            ),
        )
        assertEquals(
            emptyList<PadCommand>(),
            pad.onMove(
                listOf(
                    frame(
                        20,
                        point(0, 101f, 100f),
                        point(1, 201f, 100f),
                        point(2, 301f, 100f),
                    ),
                ),
            ),
        )

        assertEquals(
            click(MouseButton.MIDDLE),
            pad.pointerUp(
                120,
                point(0, 101f, 100f),
                point(1, 201f, 100f),
                point(2, 301f, 100f),
            ),
        )
        // The last finger's ACTION_UP must not emit a second click.
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(150, point(0, 101f, 100f)),
        )
    }

    @Test
    fun aSlightlyShakyThreeFingerTapStillClicksMiddle() {
        val pad = PadGesture()

        pad.onDown(
            frame(0, point(0, 100f, 100f), point(1, 200f, 100f), point(2, 300f, 100f)),
        )
        pad.onMove(
            listOf(
                frame(20, point(0, 110f, 110f), point(1, 210f, 110f), point(2, 310f, 110f)),
            ),
        )

        assertEquals(
            click(MouseButton.MIDDLE),
            pad.pointerUp(
                120,
                point(0, 110f, 110f),
                point(1, 210f, 110f),
                point(2, 310f, 110f),
            ),
        )
    }

    @Test
    fun aSlowThreeFingerTapStillClicksMiddle() {
        val pad = PadGesture()

        pad.onDown(
            frame(0, point(0, 100f, 100f), point(1, 200f, 100f), point(2, 300f, 100f)),
        )

        assertEquals(
            click(MouseButton.MIDDLE),
            pad.pointerUp(
                500,
                point(0, 100f, 100f),
                point(1, 200f, 100f),
                point(2, 300f, 100f),
            ),
        )
    }

    @Test
    fun aThreeFingerGestureThatMovesIsNotAMiddleClick() {
        val pad = PadGesture()

        pad.onDown(
            frame(0, point(0, 100f, 100f), point(1, 200f, 100f), point(2, 300f, 100f)),
        )
        pad.onMove(
            listOf(
                frame(20, point(0, 140f, 140f), point(1, 240f, 140f), point(2, 340f, 140f)),
            ),
        )

        assertEquals(
            emptyList<PadCommand>(),
            pad.pointerUp(
                120,
                point(0, 140f, 140f),
                point(1, 240f, 140f),
                point(2, 340f, 140f),
            ),
        )
        assertEquals(emptyList<PadCommand>(), pad.finalUp(150, point(0, 140f, 140f)))
    }

    @Test
    fun aThreeFingerTwistIsNotAMiddleClick() {
        val pad = PadGesture()

        pad.onDown(
            frame(0, point(0, 100f, 100f), point(1, 200f, 100f), point(2, 300f, 100f)),
        )
        // The two outer fingers swap inward, so the centroid never moves.
        pad.onMove(
            listOf(
                frame(20, point(0, 140f, 100f), point(1, 200f, 100f), point(2, 260f, 100f)),
            ),
        )

        assertEquals(
            emptyList<PadCommand>(),
            pad.pointerUp(
                120,
                point(0, 140f, 100f),
                point(1, 200f, 100f),
                point(2, 260f, 100f),
            ),
        )
        assertEquals(emptyList<PadCommand>(), pad.finalUp(150, point(0, 140f, 100f)))
    }

    @Test
    fun aThirdFingerDuringAScrollIsNotAMiddleClick() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 100f, 200f, 100f)
        pad.twoFingerMove(25, 100f, 145f, 200f, 145f)

        val joined = pad.onDown(
            frame(
                30,
                point(0, 100f, 145f),
                point(1, 200f, 145f),
                point(2, 300f, 145f),
            ),
        )
        val finish = joined.filterIsInstance<PadCommand.Scroll>().single()
        assertTrue("the interrupted scroll must finish", finish.finish)

        assertEquals(
            emptyList<PadCommand>(),
            pad.pointerUp(
                140,
                point(0, 100f, 145f),
                point(1, 200f, 145f),
                point(2, 300f, 145f),
            ),
        )
        assertEquals(emptyList<PadCommand>(), pad.finalUp(150, point(0, 100f, 145f)))
    }

    @Test
    fun fourFingersAreIgnored() {
        val pad = PadGesture()

        assertEquals(
            emptyList<PadCommand>(),
            pad.onDown(
                frame(
                    0,
                    point(0, 100f, 100f),
                    point(1, 200f, 100f),
                    point(2, 300f, 100f),
                    point(3, 400f, 100f),
                ),
            ),
        )
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(100, point(0, 100f, 100f)),
        )
    }

    @Test
    fun cancelDropsTheGestureWithoutAClick() {
        val pad = PadGesture()

        pad.downOne(0)
        assertEquals(emptyList<PadCommand>(), pad.onCancel())
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(100, point(0, 100f, 100f)),
        )
    }

    // Every one of these was terminal before the explicit final-up signal.

    @Test
    fun tappingAgainAfterATapClicksAgain() {
        val pad = PadGesture()

        assertEquals(click(MouseButton.LEFT), pad.tap(0))
        // Outside the 320 ms double-tap window this is a fresh single tap.
        assertEquals(click(MouseButton.LEFT), pad.tap(600))
    }

    @Test
    fun tappingAfterATwoFingerTapClicksLeft() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(10)
        assertEquals(
            click(MouseButton.RIGHT),
            pad.pointerUp(120, point(0, 100f, 100f), point(1, 200f, 100f)),
        )
        pad.finalUp(130, point(0, 100f, 100f))

        assertEquals(click(MouseButton.LEFT), pad.tap(200))
    }

    @Test
    fun tappingAfterATwoFingerScrollClicksLeft() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 120f, 200f, 120f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)
        pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        pad.finalUp(40, point(0, 100f, 140f))

        assertEquals(click(MouseButton.LEFT), pad.tap(200))
    }

    @Test
    fun tappingAfterAThirdFingerGestureClicksLeft() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.onDown(frame(10, point(0, 100f, 100f), point(1, 200f, 100f), point(2, 300f, 100f)))
        pad.pointerUp(30, point(0, 100f, 100f), point(1, 200f, 100f), point(2, 300f, 100f))
        pad.finalUp(40, point(0, 100f, 100f))

        assertEquals(click(MouseButton.LEFT), pad.tap(200))
    }

    @Test
    fun cancellingMidDragResetsAndTheNextTapClicks() {
        val pad = PadGesture()

        pad.downOne(0)
        val drag = pad.oneFingerMove(20, 130f)
        assertTrue(drag.any { it is PadCommand.Move })
        assertEquals(emptyList<PadCommand>(), pad.onCancel())

        assertEquals(click(MouseButton.LEFT), pad.tap(200))
    }

    @Test
    fun cancellingMidScrollFinishesItAndTheNextTapClicks() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 120f, 200f, 120f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)
        val cancelled = pad.onCancel()
        val finish = cancelled.filterIsInstance<PadCommand.Scroll>().single()
        assertTrue(finish.finish)

        assertEquals(click(MouseButton.LEFT), pad.tap(200))
    }

    @Test
    fun theAccelerationCurveIsOneAtRestAndSaturates() {
        assertEquals(1.0f, PointerAcceleration.gain(0f), 0.001f)
        assertTrue(PointerAcceleration.gain(5f) > 1.0f)
        assertTrue(PointerAcceleration.gain(10f) > PointerAcceleration.gain(5f))
        assertEquals(PointerAcceleration.MAX_GAIN, PointerAcceleration.gain(1_000f), 0.001f)
    }

    @Test
    fun scrollIsMeasuredInWheelNotches() {
        val pad = PadGesture(PadThresholds(notchDp = 40f))

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        val scroll = pad.twoFingerMove(25, 100f, 150f, 200f, 150f)
            .single() as PadCommand.Scroll

        // 50 px of centroid travel at 40 px per notch.
        assertEquals(1.25f, scroll.dy, 0.01f)
    }
}
