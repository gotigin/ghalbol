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
            if (GhalbolClosedCallTimes.another(now, since, last)) {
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

    /** The signals of calls that begin at these seconds and dial for {@code dials}. */
    private static double[] calls(double every, double dials, double... begins) {
        List<Double> all = new ArrayList<>();
        for (double begin : begins) {
            for (double t = 0; t <= dials; t += every) {
                all.add(begin + t);
            }
        }
        return all.stream().mapToDouble(Double::doubleValue).toArray();
    }

    private static void check(String what, String want, double... signals) {
        String got = rings(signals);
        if (!got.equals(want)) {
            throw new AssertionError(what + ": rings " + got + ", expected " + want);
        }
    }

    public static void main(String[] args) {
        check("one signal", "0-30", 0);
        for (double every : new double[] {4, 5, 9, 14, 22, 25}) {
            check("one long call, a signal every " + every + " s", "0-45", calls(every, 45, 0));
        }
        check("the last signal comes late", "0-45", 0, 10, 20, 30, 40, 49.9);
        check("the caller gives up after 5 s", "0-35", 0, 5);
        check("a call back 5 s after a whole one", "0-45 54-99", calls(4, 45, 0, 50));
        check("a call back 10 s after a whole one", "0-45 55-100", calls(4, 45, 0, 55));
        check("a call back 10 s after a short one", "0-45 52-94",
                join(calls(4, 10, 0), calls(4, 45, 20)));
        check("a second call 38 s after the first began", "0-45 54-99",
                join(calls(4, 20, 0), calls(4, 45, 38)));
        check("a call back after the ringing ended", "0-35 40-85",
                join(new double[] {0, 5}, calls(4, 45, 40)));
        if (!GhalbolClosedCallTimes.another(1_000, 101_000, 101_000)) {
            throw new AssertionError("the clock was set back: a new call");
        }
    }

    private static double[] join(double[] a, double[] b) {
        double[] all = java.util.Arrays.copyOf(a, a.length + b.length);
        System.arraycopy(b, 0, all, a.length, b.length);
        return all;
    }
}
