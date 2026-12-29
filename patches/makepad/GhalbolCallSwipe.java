package dev.makepad.android;

/**
 * What a finger on Accept or Decline of the call page means. A tap counts as always. A swipe counts
 * when it began on the button and went {@link #FAR} in any direction, because people swipe up, to
 * the side or out of a circle, as they learned it on their phone. Anything shorter that leaves the
 * button does nothing. Measures are in dp. No Android here: scripts/check_call_swipe.sh tries it.
 */
final class GhalbolCallSwipe {
    static final int NOTHING = 0;
    static final int TAP = 1;
    static final int SWIPE = 2;

    static final float FAR = 64;
    /** Below this a finger only trembles, and the button keeps still. */
    static final float STILL = 8;
    /** Cloth creeps over the glass in a pocket; a hand is quicker. */
    static final long SLOW_MS = 1500;

    private float mX;
    private float mY;
    private long mSince;
    private boolean mSpoiled;
    private boolean mMoves;
    float dx;
    float dy;

    void down(float x, float y, long now) {
        mX = x;
        mY = y;
        mSince = now;
        mSpoiled = false;
        mMoves = false;
        dx = 0;
        dy = 0;
    }

    /** A second finger, or something close to the screen: only a tap can still count. */
    void spoil() {
        mSpoiled = true;
    }

    /** True once the button follows the finger. */
    boolean move(float x, float y) {
        dx = x - mX;
        dy = y - mY;
        mMoves |= far(STILL);
        return mMoves;
    }

    int up(boolean onButton, long now) {
        if (far(FAR) && !mSpoiled && now - mSince <= SLOW_MS) {
            return SWIPE;
        }
        return onButton ? TAP : NOTHING;
    }

    private boolean far(float distance) {
        return dx * dx + dy * dy >= distance * distance;
    }
}
