package dev.makepad.android;

/** Whose notices are in the bundle, by their numbers: see {@code message_notify.rs}. */
final class GhalbolNoticeBundle {
    /** The first number after those of the notices in it. */
    static final int ID = 92_000;

    private static final int MESSAGES = 72_000;
    /** As far from a person's message to their missed call. */
    private static final int PEOPLE = 10_000;

    private GhalbolNoticeBundle() {}

    static boolean isOfChat(int id) {
        return id >= MESSAGES && id < ID;
    }

    /** A message and a missed call of the same person belong to one chat. */
    static boolean isOneChat(int[] ids) {
        for (int id : ids) {
            if ((id - ids[0]) % PEOPLE != 0) {
                return false;
            }
        }
        return ids.length > 0;
    }
}
