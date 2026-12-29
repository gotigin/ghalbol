package dev.makepad.android;

import java.util.ArrayList;
import java.util.List;

/** Run by scripts/check_closed_call_times.sh. */
final class GhalbolClosedCallTimesTest {
    /** When the phone rings, as "from-to" in seconds, for signals that come at these seconds. */
    private static String rings(double... signals) {
        // As in GhalbolClosedCall.ring, on a clock that is far from zero, as the real one.
        long start = 1_798_000_000_000L;
        long since = 0;
        long last = 0;
        List<long[]> rings = new ArrayList<>();
        for (double signal : signals) {
            long now = start + (long) (signal * 1000);
            boolean over = !rings.isEmpty() && now >= rings.get(rings.size() - 1)[1];
            if (over || GhalbolClosedCallTimes.another(now, since, last, false)) {
                if (!over && !rings.isEmpty()) {
                    rings.get(rings.size() - 1)[1] = now;
                }
                since = now;
                rings.add(new long[] {now, GhalbolClosedCallTimes.end(now, now)});
            } else if (!over) {
                rings.get(rings.size() - 1)[1] = GhalbolClosedCallTimes.end(since, now);
            }
            last = now;
        }
        StringBuilder text = new StringBuilder();
        for (long[] ring : rings) {
            text.append(text.length() == 0 ? "" : " ")
                    .append((ring[0] - start) / 1000)
                    .append('-')
                    .append((ring[1] - start) / 1000);
        }
        return text.toString();
    }

    /**
     * The signals of calls that begin at these seconds and dial for {@code dials}: every 5 seconds, up
     * to 30 seconds after the beginning (ghalbol_core/src/wake.rs).
     */
    private static double[] calls(double dials, double... begins) {
        List<Double> all = new ArrayList<>();
        for (double begin : begins) {
            for (double t = 0; t <= Math.min(dials, 30); t += 5) {
                all.add(begin + t);
            }
        }
        return all.stream().mapToDouble(Double::doubleValue).toArray();
    }

    /** The phone rings from {@code begin} for 45 seconds, whatever rang before. */
    private static void ringsAsLongAsItDials(double[] signals, double begin) {
        double at = begin;
        for (String ring : rings(signals).split(" ")) {
            String[] ends = ring.split("-");
            if (Double.parseDouble(ends[0]) <= at) {
                at = Math.max(at, Double.parseDouble(ends[1]));
            }
        }
        if (at < begin + 44) {
            throw new AssertionError("a call from " + begin + " s: silent at " + at + ", " + rings(signals));
        }
    }

    private static void check(String what, String want, double... signals) {
        String got = rings(signals);
        if (!got.equals(want)) {
            throw new AssertionError(what + ": rings " + got + ", expected " + want);
        }
    }

    public static void main(String[] args) {
        check("one signal", "0-15", 0);
        check("one long call", "0-45", calls(45, 0));
        check("any one signal but the last gets lost", "0-45", 0, 10, 15, 20, 25, 30);
        check("two that are not neighbors get lost", "0-45", 0, 10, 20, 25, 30);
        check("the last signal gets lost", "0-40", 0, 5, 10, 15, 20, 25);
        check("the last signal comes late", "0-49", 0, 5, 10, 15, 20, 25, 34.9);
        check("the caller gives up after 7 s", "0-20", calls(7, 0));
        check("a call back 5 s after a whole one", "0-45 50-95", calls(45, 0, 50));
        check("a call back 10 s after a call of 12 s", "0-67", join(calls(12, 0), calls(45, 22)));
        check("a call back 3 s after a call of 12 s", "0-60", join(calls(12, 0), calls(45, 15)));
        check("a call back 20 s after a call of 12 s", "0-25 32-77", join(calls(12, 0), calls(45, 32)));
        for (double begin = 13; begin < 60; begin += 0.5) {
            ringsAsLongAsItDials(join(calls(12, 0), calls(45, begin)), begin);
        }
        check("three calls in a row", "0-80 80-115", join(calls(45, 0), calls(45, 35, 70)));
        check("a caller with version 1.1.1", "0-35 44-59", 0, 5, 10, 15, 20, 44);
        if (GhalbolClosedCallTimes.another(125_000, 100_000, 105_000, false)) {
            throw new AssertionError("it still rings, and a late signal makes it start again");
        }
        if (!GhalbolClosedCallTimes.another(125_000, 0, 105_000, false)) {
            throw new AssertionError("the ringing is over: a new call");
        }
        // Declined: the rest of that call stays silent, also from 1.1.1.
        for (long s : new long[] {5, 15, 25, 44}) {
            if (GhalbolClosedCallTimes.another(100_000 + s * 1000, 100_000, 100_000, true)) {
                throw new AssertionError("declined, and rings again after " + s + " s");
            }
        }
        if (!GhalbolClosedCallTimes.another(151_000, 100_000, 130_000, true)) {
            throw new AssertionError("a call after the declined one stays silent");
        }
        // Looking again and again ends on the second, and never waits long enough for Android to be late.
        long now = 0;
        int looks = 0;
        while (now < 15_000) {
            long wait = GhalbolClosedCallTimes.look(now, 15_000);
            if (wait <= 0 || wait >= 10_000) {
                throw new AssertionError("an alarm in " + wait + " ms");
            }
            now += wait;
            looks++;
        }
        if (now != 15_000 || looks != 2) {
            throw new AssertionError("looks " + looks + " times, until " + now);
        }
        // The notice's own time, for phones that delete the alarm: one call, then only for a second one.
        checkNotice(0, 46_000);
        checkNotice(20_000, 26_000);
        checkNotice(46_000, 44_000);
        if (!GhalbolClosedCallTimes.overWithNotice(146_000, 100_000, 130_000)
                || !GhalbolClosedCallTimes.overWithNotice(146_000, 100_000, 133_900)
                || GhalbolClosedCallTimes.overWithNotice(146_000, 100_000, 140_000)) {
            throw new AssertionError("the notice went by itself: over after one call, not after two");
        }
        if (!GhalbolClosedCallTimes.another(1_000, 101_000, 101_000, false)) {
            throw new AssertionError("the clock was set back: a new call");
        }
    }

    private static void checkNotice(long passed, long want) {
        long got = GhalbolClosedCallTimes.notice(passed);
        if (got != want) {
            throw new AssertionError("a notice after " + passed + " ms stays " + got + ", expected " + want);
        }
    }

    private static double[] join(double[] a, double[] b) {
        double[] all = java.util.Arrays.copyOf(a, a.length + b.length);
        System.arraycopy(b, 0, all, a.length, b.length);
        return all;
    }
}
