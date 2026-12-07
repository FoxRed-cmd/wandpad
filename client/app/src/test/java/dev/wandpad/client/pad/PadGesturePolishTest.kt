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

    private fun PadGesture.tap(timeMs: Long): PadOutput {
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
    fun detachingWhileGlidingFinishesTheScrollImmediately() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 110f, 200f, 110f)
        pad.twoFingerMove(25, 100f, 140f, 200f, 140f)
        pad.pointerUp(30, point(0, 100f, 140f), point(1, 200f, 140f))
        assertTrue(pad.hasInertia)

        val detached = pad.onDetach()
        assertTrue("detach must send the closing finish now", detached.scrolls().single().finish)
        assertFalse(pad.hasInertia)
        assertEquals(emptyList<PadCommand>(), pad.onDetach())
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
    fun aHostWithoutKeyboardNeverPinchesAndNeverPressesCtrl() {
        val pad = PadGesture(pinchEnabled = false)

        pad.downOne(0)
        pad.secondFinger(5)
        val spread = pad.twoFingerMove(15, 90f, 100f, 210f, 100f)

        assertTrue("mouse-only Host must not receive a key", spread.keys().isEmpty())
        assertTrue("mouse-only Host must not receive pinch wheel storms", spread.scrolls().isEmpty())
        assertTrue("pinch must not leave Ctrl held", pad.onCancel().keys().isEmpty())
    }

    @Test
    fun aMouseOnlyHostStillScrollsWithTwoFingers() {
        val pad = PadGesture(pinchEnabled = false)

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 100f, 100f, 200f, 100f)
        val commands = pad.twoFingerMove(25, 100f, 140f, 200f, 140f)

        assertTrue(commands.keys().isEmpty())
        assertTrue("centroid motion remains a normal scroll", commands.scrolls().any { it.dy > 0f })
        assertTrue(commands.scrolls().none { it.finish })
    }

    @Test
    fun aQuickSpreadOnAMouseOnlyHostIsNeitherAPinchNorARightClick() {
        val pad = PadGesture(pinchEnabled = false)

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 90f, 100f, 210f, 100f)
        val end = pad.finalUp(100, point(0, 90f, 100f), point(1, 210f, 100f))

        assertTrue(end.keys().isEmpty())
        assertTrue("a spread must not become a right click", end.buttons().isEmpty())
    }

    @Test
    fun aSecondFingerDuringAnActiveDoubleTapDragReleasesTheLeftButton() {
        val pad = PadGesture()

        pad.tap(0)
        pad.downOne(200, x = 101f)
        pad.oneFingerMove(240, x = 130f)
        val interrupted = pad.secondFinger(260)

        assertEquals(
            listOf(PadCommand.Button(MouseButton.LEFT, down = false)),
            interrupted.buttons(),
        )
        val end = pad.finalUp(300, point(0, 100f, 100f))
        assertTrue(
            "no left button may stay held",
            end.buttons().none { it.button == MouseButton.LEFT },
        )
    }

    @Test
    fun aSecondFingerDuringAPendingDoubleTapNeverPressesTheLeftButton() {
        val pad = PadGesture()

        pad.tap(0)
        pad.downOne(200, x = 101f)
        val interrupted = pad.secondFinger(220)

        assertTrue(
            "a pending second tap must not leave a press behind",
            interrupted.buttons().isEmpty(),
        )
        pad.finalUp(300, point(0, 100f, 100f))
    }

    @Test
    fun aPinchHostWithKeyboardStillPinches() {
        val pad = PadGesture(pinchEnabled = true)

        pad.downOne(0)
        pad.secondFinger(5)
        val commands = pad.twoFingerMove(15, 90f, 100f, 210f, 100f)

        assertEquals(
            listOf(PadCommand.Key(PadGesture.KEY_LEFTCTRL, down = true)),
            commands.keys(),
        )
    }

    @Test
    fun cancellingAPinchLeavesNoHalfPressedCtrl() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 90f, 100f, 210f, 100f)

        val cancelled = pad.onCancel()
        assertEquals(
            listOf(PadCommand.Key(PadGesture.KEY_LEFTCTRL, down = false)),
            cancelled.keys(),
        )
        assertTrue("a second cancel must not release Ctrl again", pad.onCancel().keys().isEmpty())

        val next = pad.tap(300)
        assertTrue("the next tap must not carry a modifier", next.keys().isEmpty())
        assertEquals(listOf(true, false), next.buttons().map { it.down })
    }

    @Test
    fun detachingDuringAPinchReleasesCtrlOnce() {
        val pad = PadGesture()

        pad.downOne(0)
        pad.secondFinger(5)
        pad.twoFingerMove(15, 90f, 100f, 210f, 100f)

        val detached = pad.onDetach()
        assertEquals(
            listOf(PadCommand.Key(PadGesture.KEY_LEFTCTRL, down = false)),
            detached.keys(),
        )
        assertTrue(detached.scrolls().single().finish)
        assertTrue(pad.onDetach().keys().isEmpty())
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
    fun aDoubleTapDragMovesFirstSoTheHostDoesNotSeeADoubleClick() {
        val pad = PadGesture()

        assertEquals(listOf(true, false), pad.tap(0).buttons().map { it.down })

        val secondDown = pad.downOne(200, x = 101f)
        assertEquals(
            "the delayed second tap must not press on down",
            emptyList<PadCommand>(),
            secondDown,
        )

        pad.oneFingerMove(220, x = 102f)
        val crossed = pad.oneFingerMove(240, x = 130f)
        val moveIndex = crossed.indexOfFirst { it is PadCommand.Move }
        val pressIndex = crossed.indexOfFirst {
            it is PadCommand.Button && it.button == MouseButton.LEFT && it.down
        }
        assertTrue("the drag must emit a pointer move", moveIndex >= 0)
        assertTrue(
            "the pointer must move away from the first click before pressing",
            pressIndex > moveIndex,
        )
        val move = crossed[moveIndex] as PadCommand.Move
        assertTrue(
            "the escape move must clear the Host double-click rectangle, got ${move.dx}",
            move.dx >= PadGesture.DOUBLE_CLICK_ESCAPE_PX,
        )

        val held = pad.oneFingerMove(260, x = 150f).buttons()
        assertTrue("drag must not press the button again", held.isEmpty())

        val released = pad.finalUp(300, point(0, 150f, 100f)).buttons()
        assertEquals(listOf(PadCommand.Button(MouseButton.LEFT, down = false)), released)
    }

    @Test
    fun aStationarySecondTapIsExactlyOneClickAtRelease() {
        val pad = PadGesture()

        pad.tap(0)
        val secondDown = pad.downOne(200, x = 101f)
        assertEquals(
            "the second click waits for the release, not the down",
            emptyList<PadCommand>(),
            secondDown,
        )

        val commands = pad.finalUp(300, point(0, 101f, 100f))
        assertEquals(
            listOf(
                PadCommand.Button(MouseButton.LEFT, down = true),
                PadCommand.Button(MouseButton.LEFT, down = false),
            ),
            commands.buttons(),
        )
        assertTrue("double-tap-and-release is a click, so it haptics", commands.clickHaptic)
    }

    @Test
    fun aDoubleTapAndHoldWithoutMovementStillClicksAtRelease() {
        val pad = PadGesture()

        pad.tap(0)
        assertEquals(emptyList<PadCommand>(), pad.downOne(200, x = 101f))

        // Hold for 400 ms without moving: still a second click because it is
        // inside the double-tap hold window.
        assertEquals(emptyList<PadCommand>(), pad.oneFingerMove(600, x = 101f))
        val release = pad.finalUp(600, point(0, 101f, 100f))
        assertEquals(
            listOf(
                PadCommand.Button(MouseButton.LEFT, down = true),
                PadCommand.Button(MouseButton.LEFT, down = false),
            ),
            release.buttons(),
        )
    }

    @Test
    fun aVeryLongSecondHoldWithoutMovementDoesNotClick() {
        val pad = PadGesture()

        pad.tap(0)
        assertEquals(emptyList<PadCommand>(), pad.downOne(200, x = 101f))
        assertEquals(emptyList<PadCommand>(), pad.oneFingerMove(1_200, x = 101f))

        assertEquals(emptyList<PadCommand>(), pad.finalUp(1_200, point(0, 101f, 100f)))
    }

    @Test
    fun cancellingAPendingDoubleTapLeavesNothingHeld() {
        val pad = PadGesture()

        pad.tap(0)
        assertEquals(emptyList<PadCommand>(), pad.downOne(200, x = 101f))

        assertEquals(emptyList<PadCommand>(), pad.onCancel())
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
    fun cancellingAnActiveDoubleTapDragReleasesTheButton() {
        val pad = PadGesture()

        pad.tap(0)
        pad.downOne(200, x = 101f)
        val pressed = pad.oneFingerMove(240, x = 130f).buttons()
        assertEquals(listOf(PadCommand.Button(MouseButton.LEFT, down = true)), pressed)

        val cancelled = pad.onCancel().buttons()
        assertEquals(listOf(PadCommand.Button(MouseButton.LEFT, down = false)), cancelled)
        assertEquals(emptyList<PadCommand>(), pad.onCancel())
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

    @Test
    fun aCompletedClickIsFlaggedForHapticsButADragIsNot() {
        val tap = PadGesture().tap(0)
        assertTrue("a tap must request one haptic", tap.clickHaptic)
        assertEquals(2, tap.buttons().size)

        val dragPad = PadGesture()
        dragPad.downOne(0)
        val drag = dragPad.finalUp(200, point(0, 40f, 100f))
        assertTrue("a drag is not a click", drag.buttons().isEmpty())
        assertFalse("a drag must not haptic", drag.clickHaptic)

        val dragPad2 = PadGesture()
        dragPad2.downOne(0)
        dragPad2.oneFingerMove(20, x = 40f)
        assertFalse("ordinary motion must not haptic", dragPad2.finalUp(40, point(0, 40f, 100f)).clickHaptic)
    }

    // ----- Palm rejection -----------------------------------------------

    @Test
    fun aGestureThatStartsWithAPalmNeverClicks() {
        val pad = PadGesture(PadThresholds(palmThresholdDp = 96f), density = 1f)

        assertEquals(
            emptyList<PadCommand>(),
            pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 240f))),
        )
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(100, point(0, 100f, 100f, touchMajor = 240f)),
        )
    }

    @Test
    fun aPalmTouchingWithAFingerRejectsTheWholeStart() {
        val pad = PadGesture(PadThresholds(palmThresholdDp = 96f), density = 1f)

        val commands = pad.onDown(
            frame(
                0,
                point(0, 100f, 100f, touchMajor = 8f),
                point(1, 300f, 300f, touchMajor = 240f),
            ),
        )
        assertTrue(commands.isEmpty())
        assertEquals(
            emptyList<PadCommand>(),
            pad.finalUp(100, point(0, 100f, 100f, touchMajor = 8f)),
        )
    }

    @Test
    fun aNormalFingertipWellBelowThePalmThresholdStillTaps() {
        val pad = PadGesture(PadThresholds(palmThresholdDp = 96f), density = 1f)

        // Touch major is px. 63 px is 10 mm on an mdpi screen: a large but
        // normal fingertip, and it must never be rejected as a palm.
        pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 63f)))
        val commands = pad.finalUp(100, point(0, 101f, 100f, touchMajor = 63f))

        assertEquals(
            listOf(
                PadCommand.Button(MouseButton.LEFT, down = true),
                PadCommand.Button(MouseButton.LEFT, down = false),
            ),
            commands.buttons(),
        )
    }

    @Test
    fun anUnknownZeroTouchMajorIsTreatedAsANormalFinger() {
        val pad = PadGesture(PadThresholds(palmThresholdDp = 96f), density = 1f)

        pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 0f)))
        val commands = pad.finalUp(100, point(0, 101f, 100f, touchMajor = 0f))

        assertEquals(2, commands.buttons().size)
    }

    @Test
    fun twoNormalFingersAreNotRejectedAsPalms() {
        val pad = PadGesture(PadThresholds(palmThresholdDp = 96f), density = 1f)

        pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 63f)))
        pad.onDown(
            frame(
                5,
                point(0, 100f, 100f, touchMajor = 63f),
                point(1, 200f, 100f, touchMajor = 63f),
            ),
        )
        pad.twoFingerMove(15, 100f, 100f, 200f, 100f)
        val commands = pad.twoFingerMove(25, 100f, 140f, 200f, 140f)

        assertTrue("normal fingers must still scroll", commands.scrolls().any { it.dy > 0f })
    }

    @Test
    fun thePalmThresholdScalesWithDensity() {
        // 60 px is a finger at 2x density (30 dp), but below a 96 dp palm
        // threshold only because the threshold is density-aware.
        val pad = PadGesture(PadThresholds(palmThresholdDp = 96f), density = 2f)
        pad.onDown(frame(0, point(0, 100f, 100f, touchMajor = 60f)))
        val commands = pad.finalUp(100, point(0, 101f, 100f, touchMajor = 60f))
        assertEquals(2, commands.buttons().size)
    }

    // ----- Edge dead zones ----------------------------------------------

    private fun edgePad() = PadGesture(
        PadThresholds(edgeLeftDp = 24f, edgeRightDp = 24f),
    ).also {
        it.setViewport(widthPx = 1000f)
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
    fun theEdgeDeadZoneCanFollowTheRealSystemInset() {
        // A 20 dp system back inset with the Pad already 12 dp from the edge
        // leaves only 8 dp dead inside the Pad.
        val zones = PadEdgeZones.fromSystemGestures(
            leftInsetPx = 40,
            rightInsetPx = 40,
            viewLeftPx = 24,
            viewRightPx = 976,
            windowWidthPx = 1000,
            density = 2f,
        )
        assertEquals(8f, zones.leftDp, 0.01f)
        assertEquals(8f, zones.rightDp, 0.01f)
    }

    @Test
    fun theEdgeDeadZoneFallsBackTo24DpWhenInsetsAreUnknown() {
        val zones = PadEdgeZones.fromSystemGestures(
            leftInsetPx = 0,
            rightInsetPx = 0,
            viewLeftPx = 24,
            viewRightPx = 976,
            windowWidthPx = 1000,
            density = 2f,
        )
        assertEquals(24f, zones.leftDp, 0.01f)
        assertEquals(24f, zones.rightDp, 0.01f)
    }

    @Test
    fun aPadAlreadyOutsideTheSystemInsetHasNoDeadZone() {
        val zones = PadEdgeZones.fromSystemGestures(
            leftInsetPx = 40,
            rightInsetPx = 40,
            viewLeftPx = 80,
            viewRightPx = 920,
            windowWidthPx = 1000,
            density = 2f,
        )
        assertEquals(0f, zones.leftDp, 0.01f)
        assertEquals(0f, zones.rightDp, 0.01f)
    }

    @Test
    fun theRecogniserUsesTheInsetDerivedDeadZone() {
        val pad = PadGesture(PadThresholds(edgeLeftDp = 8f, edgeRightDp = 8f), density = 2f)
        pad.setViewport(widthPx = 1000f)

        // 10 px = 5 dp at 2x: inside the computed system strip.
        assertEquals(emptyList<PadCommand>(), pad.downOne(0, x = 10f))
        assertEquals(emptyList<PadCommand>(), pad.finalUp(100, point(0, 10f, 100f)))

        // 60 px = 30 dp: beyond the 8 dp dead zone, so it may tap.
        val accepted = PadGesture(PadThresholds(edgeLeftDp = 8f, edgeRightDp = 8f), density = 2f)
        accepted.setViewport(widthPx = 1000f)
        accepted.downOne(0, x = 60f)
        assertEquals(2, accepted.finalUp(100, point(0, 60f, 100f)).buttons().size)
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
        val normal = PadGesture(PadThresholds(notchDp = 40f), density = 1f)
        normal.downOne(0)
        normal.secondFinger(5)
        normal.twoFingerMove(15, 100f, 100f, 200f, 100f)
        val normalScroll = normal.twoFingerMove(25, 100f, 140f, 200f, 140f)
            .scrolls().single()

        val dense = PadGesture(PadThresholds(notchDp = 40f), density = 2f)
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
