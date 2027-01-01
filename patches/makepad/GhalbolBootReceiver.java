package dev.makepad.android;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.service.notification.StatusBarNotification;

/**
 * After a phone restart (or an app update), GhalBol is not running. If the person chose that this
 * device does not ask for the password, {@link GhalbolStart} opens the account here. Otherwise the
 * identity stays locked until the person unlocks it. Android 10+ does not
 * let an app open its own screen from the background, so instead post a firm notification
 * whose tap opens the app (a notification tap is an allowed activity start).
 *
 * <p>Same channel ({@code ghalbol}) and id (71002, {@code UNLOCK_ID} in
 * {@code incoming_call_android.rs}) as the native "unlock needed" prompt, so the app's existing
 * {@code dismiss_unlock_prompt()} clears it as soon as the network starts after unlock.
 */
public final class GhalbolBootReceiver extends BroadcastReceiver {
    static final int UNLOCK_NOTIFICATION_ID = 71002;

    /** The caller's note is in the mailbox within seconds; the signal for it may take a little longer. */
    private static final long OF_THE_SAME_CALL_MS = 60 * 1000;

    @Override
    public void onReceive(final Context context, Intent intent) {
        if (intent == null) {
            return;
        }
        String action = intent.getAction();
        final String title;
        final String body;
        if (Intent.ACTION_BOOT_COMPLETED.equals(action)) {
            title =
                    text(
                            context,
                            "notify_boot_title",
                            "GhalBol is off \u2014 you can't receive messages or calls");
            body =
                    text(
                            context,
                            "notify_boot_body",
                            "Your phone restarted, so GhalBol stopped. Tap here to open and unlock"
                                    + " it. Until you do, new messages and calls will not reach"
                                    + " you.");
        } else if (Intent.ACTION_MY_PACKAGE_REPLACED.equals(action)) {
            title =
                    text(
                            context,
                            "notify_update_title",
                            "GhalBol was updated \u2014 open it to keep getting messages");
            body =
                    text(
                            context,
                            "notify_update_body",
                            "The update closed GhalBol. Tap here to open and unlock it. Until you"
                                    + " do, new messages and calls will not reach you.");
        } else {
            return;
        }
        final boolean updated = Intent.ACTION_MY_PACKAGE_REPLACED.equals(action);
        final PendingResult result = goAsync();
        GhalbolStart.open(
                context,
                new GhalbolStart.Done() {
                    @Override
                    public void done(boolean open) {
                        try {
                            if (!open && !GhalbolOff.isLoggedOut(context)) {
                                if (updated) {
                                    GhalbolOff.closedByUpdate(context);
                                }
                                postUnlockNotice(context, title, body, false);
                            }
                        } catch (RuntimeException ignored) {
                            // Never crash the receiver (e.g. notifications not allowed on
                            // Android 13+).
                        } finally {
                            result.finish();
                        }
                    }
                });
    }

    /** The process was ended in the background: the same notice, without a reason to explain. */
    static void postStoppedNotice(Context context) {
        postStoppedNotice(context, false);
    }

    /**
     * Something waits in the mailbox of a closed account. A missed call that the person has not seen
     * keeps its place: soon after it comes the caller's note about that same call, which is no news.
     */
    static void postWaitingNotice(Context context) {
        try {
            NotificationManager nm =
                    (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
            String missed = text(context, "notify_missed_call", "Missed call");
            for (StatusBarNotification notice : nm.getActiveNotifications()) {
                if (notice.getId() != UNLOCK_NOTIFICATION_ID
                        || !missed.contentEquals(
                                notice.getNotification()
                                        .extras
                                        .getCharSequence(Notification.EXTRA_TITLE, ""))) {
                    continue;
                }
                if (System.currentTimeMillis() - notice.getPostTime() > OF_THE_SAME_CALL_MS) {
                    postUnlockNotice(
                            context,
                            missed,
                            text(
                                    context,
                                    "notify_unlock_to_receive",
                                    "Enter your password to receive messages"),
                            false);
                }
                return;
            }
        } catch (RuntimeException ignored) {
            // As above.
        }
        postStoppedNotice(context);
    }

    /** {@code silent}: the person was just told by the ringing of a call. */
    static void postStoppedNotice(Context context, boolean silent) {
        try {
            postUnlockNotice(
                    context,
                    text(
                            context,
                            "notify_boot_title",
                            "GhalBol is off \u2014 you can't receive messages or calls"),
                    text(
                            context,
                            "notify_unlock_to_receive",
                            "Enter your password to receive messages"),
                    silent);
        } catch (RuntimeException ignored) {
            // As above.
        }
    }

    /**
     * It rang and nobody opened the app: see {@link GhalbolClosedCall}. {@code ringing}: it still rings,
     * and this phone will not let us say so later.
     */
    static void postMissedCallNotice(Context context, boolean ringing) {
        postUnlockNotice(
                context,
                text(context, "notify_missed_call", "Missed call"),
                text(
                        context,
                        "notify_unlock_to_receive",
                        "Enter your password to receive messages"),
                true,
                ringing);
    }

    /**
     * A notice word in the language the person chose in GhalBol. The app writes them to
     * {@code files/ghalbol_notice_texts.tsv} (one {@code key<TAB>text} line each) whenever the
     * language is set ({@code write_notice_texts} in {@code incoming_call_android.rs}), so they
     * are there after a restart, before any Rust runs. No file or no key: {@code fallback}.
     */
    static String text(Context context, String key, String fallback) {
        if (context == null) {
            return fallback;
        }
        java.io.File file = new java.io.File(context.getFilesDir(), "ghalbol_notice_texts.tsv");
        if (!file.isFile() || file.length() > 64 * 1024) {
            return fallback;
        }
        try (java.io.BufferedReader in =
                new java.io.BufferedReader(
                        new java.io.InputStreamReader(
                                new java.io.FileInputStream(file),
                                java.nio.charset.StandardCharsets.UTF_8))) {
            String line;
            while ((line = in.readLine()) != null) {
                int tab = line.indexOf('\t');
                if (tab > 0 && line.substring(0, tab).equals(key)) {
                    String value = line.substring(tab + 1).trim();
                    return value.isEmpty() ? fallback : value;
                }
            }
        } catch (java.io.IOException | RuntimeException ignored) {
            // English is always a safe answer.
        }
        return fallback;
    }

    private static void postUnlockNotice(
            Context context, String title, String body, boolean silent) {
        postUnlockNotice(context, title, body, silent, false);
    }

    private static void postUnlockNotice(
            Context context, String title, String body, boolean silent, boolean evenIfItRings) {
        if (!evenIfItRings && GhalbolClosedCall.left(context) > 0) {
            // It rings. When that ends, a notice says so.
            return;
        }
        NotificationManager nm =
                (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null) {
            return;
        }
        Intent launch =
                context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
        if (launch == null) {
            return;
        }
        launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            piFlags |= PendingIntent.FLAG_IMMUTABLE;
        }
        PendingIntent open =
                PendingIntent.getActivity(context, UNLOCK_NOTIFICATION_ID, launch, piFlags);

        Notification.Builder b;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            b = new Notification.Builder(context, GhalbolChatNotices.channel(context));
        } else {
            b = new Notification.Builder(context).setPriority(Notification.PRIORITY_HIGH);
        }
        b.setSmallIcon(android.R.drawable.stat_sys_warning)
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(new Notification.BigTextStyle().bigText(body))
                .setCategory(Notification.CATEGORY_STATUS)
                .setContentIntent(open)
                // Stays put until the app opens it (tap) or clears it after unlock.
                .setOngoing(true)
                .setAutoCancel(true)
                .setShowWhen(true);
        if (silent && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            // A sound here is needless, and since Android 15 it mutes a call that rings within 10
            // seconds after it. A member of a group whose summary sounds, and there is none.
            b.setGroup("ghalbol_silent").setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY);
        }
        nm.notify(UNLOCK_NOTIFICATION_ID, b.build());
    }
}
