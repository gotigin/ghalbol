package dev.makepad.android;

/** Run by scripts/check_call_swipe.sh. */
final class GhalbolCallSwipeTest {
    private static void is(String what, int expected, int got) {
        if (expected != got) {
            throw new AssertionError(what + ": " + got + " instead of " + expected);
        }
    }

    private static GhalbolCallSwipe pull(float dx, float dy) {
        GhalbolCallSwipe swipe = new GhalbolCallSwipe();
        swipe.down(200, 700, 1000);
        swipe.move(200 + dx, 700 + dy);
        return swipe;
    }

    public static void main(String[] args) {
        is("tap", GhalbolCallSwipe.TAP, pull(0, 0).up(true, 1080));
        is("long press", GhalbolCallSwipe.TAP, pull(3, 2).up(true, 6000));
        is("slid within the button", GhalbolCallSwipe.TAP, pull(40, 0).up(true, 1200));
        for (float[] way : new float[][] {{0, -64}, {64, 0}, {-64, 0}, {0, 64}, {50, -50}}) {
            is("swipe", GhalbolCallSwipe.SWIPE, pull(way[0], way[1]).up(false, 1300));
        }
        is("swipe on a wide button", GhalbolCallSwipe.SWIPE, pull(90, 0).up(true, 1300));
        is("too short", GhalbolCallSwipe.NOTHING, pull(0, -60).up(false, 1300));
        is("creeping", GhalbolCallSwipe.NOTHING, pull(0, -200).up(false, 2600));
        GhalbolCallSwipe covered = pull(0, -200);
        covered.spoil();
        is("covered", GhalbolCallSwipe.NOTHING, covered.up(false, 1300));
        GhalbolCallSwipe back = pull(0, -200);
        back.move(210, 710);
        is("pulled back", GhalbolCallSwipe.NOTHING, back.up(false, 1300));
        covered.down(200, 700, 5000);
        covered.move(200, 600);
        is("the next touch is a new one", GhalbolCallSwipe.SWIPE, covered.up(false, 5200));
        if (pull(5, 5).move(205, 705) || !pull(0, -20).move(200, 680)) {
            throw new AssertionError("the button follows a finger that moves, not one that trembles");
        }
    }
}
