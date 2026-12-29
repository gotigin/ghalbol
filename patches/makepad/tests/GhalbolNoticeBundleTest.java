package dev.makepad.android;

/** Run by scripts/check_notice_bundle.sh. */
final class GhalbolNoticeBundleTest {
    private static void is(String what, boolean expected, boolean got) {
        if (expected != got) {
            throw new AssertionError(what + ": " + got);
        }
    }

    public static void main(String[] args) {
        int asha = 72_345;
        int bilal = 79_999;
        is("a message", true, GhalbolNoticeBundle.isOfChat(asha));
        is("a missed call", true, GhalbolNoticeBundle.isOfChat(bilal + 10_000));
        is("the notice that the app is on", false, GhalbolNoticeBundle.isOfChat(71_003));
        is("the bundle itself", false, GhalbolNoticeBundle.isOfChat(GhalbolNoticeBundle.ID));

        is("one message", true, GhalbolNoticeBundle.isOneChat(new int[] {asha}));
        is("message and missed call", true, GhalbolNoticeBundle.isOneChat(new int[] {asha, asha + 10_000}));
        is("missed call and message", true, GhalbolNoticeBundle.isOneChat(new int[] {asha + 10_000, asha}));
        is("two people", false, GhalbolNoticeBundle.isOneChat(new int[] {asha, bilal}));
        is(
                "a message and somebody else's call",
                false,
                GhalbolNoticeBundle.isOneChat(new int[] {asha, asha + 10_000, bilal + 10_000}));
        is("nothing", false, GhalbolNoticeBundle.isOneChat(new int[0]));
    }
}
