package dev.makepad.android;

/**
 * When a closed account rings ({@link GhalbolClosedCall}). A signal says neither whose call it is nor
 * when the call ends: only its time is known. Without anything of Android in it, so that
 * {@code scripts/check_closed_call_times.sh} can try it. All times in milliseconds.
 */
final class GhalbolClosedCallTimes {
    private GhalbolClosedCallTimes() {}

    /**
     * The caller's app asks for another signal every 5 seconds as long as it dials, and for the last
     * one 15 seconds before it gives up. Nobody tells us when it ends sooner. So the phone rings this
     * long after the last signal: one that gets lost on the way does no harm.
     */
    static final long AFTER_A_SIGNAL = 15 * 1000;

    /**
     * One notice rings no longer. A call dials for 45 seconds, but a second one may follow so soon that
     * the ringing goes on without a pause, and a new notice would make one.
     */
    static final long AT_MOST = 90 * 1000;

    /**
     * How long a whole call rings, and a second for its last signal being late. Some makers (seen on a
     * vivo, Android 15) freeze the closed app between two signals and delete its alarms. The notice then
     * goes by itself after this time.
     */
    static final long ONE_CALL = 46 * 1000;

    /** A second notice for less than this is not worth it. */
    private static final long SHORT = 3 * 1000;

    /** This long after the first signal of a declined call, a signal belongs to another one. */
    private static final long DECLINED = 50 * 1000;

    /** The longest that an alarm may be away for Android to be on time with it. */
    private static final long ON_TIME = 9900;

    /**
     * Whether a signal needs a notice of its own. {@code since}: the first signal of the call before, or
     * 0 if its ringing is over; {@code last}: its latest; {@code declined}: the person doesn't want that
     * one. A pause between signals proves nothing: a busy phone may be late with them, and apps up to
     * 1.1.1 leave up to 24 seconds between two.
     */
    static boolean another(long now, long since, long last, boolean declined) {
        if (now < last) {
            // The phone's clock was set back.
            return true;
        }
        if (declined) {
            return now - since > DECLINED;
        }
        return now - since > AT_MOST - AFTER_A_SIGNAL;
    }

    /** When the ringing ends if no other signal comes. */
    static long end(long since, long last) {
        return Math.min(last + AFTER_A_SIGNAL, since + AT_MOST);
    }

    /** How long a notice stays by itself, if it is posted this long after the first signal. */
    static long notice(long passed) {
        return passed < ONE_CALL - SHORT
                ? ONE_CALL - passed
                : Math.min(ONE_CALL, AT_MOST - passed);
    }

    /** The notice went by itself. Whether it rang long enough: a second call may have come meanwhile. */
    static boolean overWithNotice(long now, long since, long last) {
        return now < last || end(since, last) - now < SHORT;
    }

    /**
     * How long to wait before looking whether the ringing is over. Android lets an alarm that is ten
     * seconds away or more wait for up to three quarters of that time longer.
     */
    static long look(long now, long end) {
        return Math.max(0, Math.min(end - now, ON_TIME));
    }
}
