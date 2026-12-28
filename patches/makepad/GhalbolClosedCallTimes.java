package dev.makepad.android;

/**
 * When a closed account rings ({@link GhalbolClosedCall}). A signal says neither whose call it is nor
 * when the call ends: only its time is known. Without anything of Android in it, so that
 * {@code scripts/check_closed_call_times.sh} can try it. All times in milliseconds.
 */
final class GhalbolClosedCallTimes {
    private GhalbolClosedCallTimes() {}

    /**
     * The caller's app asks for another signal every few seconds as long as it dials, but nobody tells
     * us when it gives up. So the phone rings this long after the last signal.
     */
    static final long AFTER_A_SIGNAL = 30 * 1000;

    /** A call dials this long, so it rings no longer. */
    static final long AT_MOST = 45 * 1000;

    /** The last signal of a call may take this much longer on its way than the first. */
    static final long LATE = 5 * 1000;

    /**
     * Whether a signal belongs to a new call. {@code since}: the first signal of the call before;
     * {@code last}: its latest.
     */
    static boolean another(long now, long since, long last) {
        // `now < last`: the phone's clock was set back.
        return now < last || now - last > AFTER_A_SIGNAL || now - since > AT_MOST + LATE;
    }

    /** When the ringing ends if no other signal comes. */
    static long end(long since, long last) {
        return Math.min(last + AFTER_A_SIGNAL, since + AT_MOST);
    }
}
