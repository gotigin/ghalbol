package dev.makepad.android;

import android.app.AlarmManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.media.AudioAttributes;
import android.os.SystemClock;
import android.provider.Settings;

/**
 * Somebody calls while the account is closed: Android had ended the app, or the phone was restarted,
 * and only the password opens it. Who calls is then unknown. The phone rings all the same, and the
 * person opens GhalBol; the caller's app keeps trying, so the call itself arrives right after that.
 *
 * <p>The ringing belongs to the notice, not to this process: Android plays it until the notice goes,
 * with the phone's silent mode and do not disturb, also when it ends or pauses the process.
 */
public final class GhalbolClosedCall extends BroadcastReceiver {
    private static final String CHANNEL_ID = "ghalbol_calls_closed";
    /** That of every ringing call, see GhalbolCallActivity: there is one notice for it. */
    private static final int NOTICE_ID = GhalbolCallActivity.NOTICE_ID;

    private static final String SILENCE = "dev.makepad.android.SILENCE";
    private static final String OVER = "dev.makepad.android.OVER";

    /** Our mailbox gives a signal for a call half a minute to arrive, and one for a message a day. */
    private static final long CALL_LASTS_S = 60;

    /**
     * The caller's app asks for another signal as long as it dials, but nobody tells us when it gives
     * up. So each signal lets the phone ring this long, and all of them together no longer than a
     * call rings.
     */
    private static final long RING_MS = 30 * 1000;

    private static final long RING_AT_MOST_MS = 45 * 1000;

    /** Whether the signal is for a call: how long it was good for is all it says. */
    static boolean isCall(Intent signal) {
        Object lasts = signal.getExtras() == null ? null : signal.getExtras().get("google.ttl");
        try {
            long seconds = lasts == null ? 0 : Long.parseLong(lasts.toString());
            return seconds > 0 && seconds <= CALL_LASTS_S;
        } catch (NumberFormatException e) {
            return false;
        }
    }

    /** A signal for a call came, and the account stays closed. */
    static synchronized void ring(Context context) {
        long now = System.currentTimeMillis();
        SharedPreferences prefs = prefs(context);
        long since = prefs.getLong("since", 0);
        long last = prefs.getLong("last", 0);
        boolean another = now < last || now - last > RING_MS;
        if (another) {
            since = now;
        }
        prefs.edit()
                .putLong("since", since)
                .putLong("last", now)
                .putBoolean("quiet", !another && prefs.getBoolean("quiet", false))
                .putBoolean("hushed", !another && prefs.getBoolean("hushed", false))
                .commit();
        long left = left(context);
        if (left <= 0) {
            return;
        }
        // The call stands alone: next to it, "GhalBol is off" came first on Android 16.
        manager(context).cancel(GhalbolBootReceiver.UNLOCK_NOTIFICATION_ID);
        manager(context).notify(NOTICE_ID, notice(context, left));
        AlarmManager alarms = (AlarmManager) context.getSystemService(Context.ALARM_SERVICE);
        alarms.setAndAllowWhileIdle(
                AlarmManager.ELAPSED_REALTIME_WAKEUP,
                SystemClock.elapsedRealtime() + left,
                broadcast(context, OVER));
    }

    /** For how many more milliseconds it rings. */
    static long left(Context context) {
        SharedPreferences prefs = prefs(context);
        if (prefs.getBoolean("quiet", false)) {
            return 0;
        }
        long now = System.currentTimeMillis();
        long last = prefs.getLong("last", 0);
        if (now < last) {
            return 0;
        }
        return Math.min(last + RING_MS, prefs.getLong("since", 0) + RING_AT_MOST_MS) - now;
    }

    /** A volume key: the call goes on without a sound. */
    static synchronized void hush(Context context) {
        long left = left(context);
        if (left > 0) {
            prefs(context).edit().putBoolean("hushed", true).commit();
            manager(context).notify(NOTICE_ID, notice(context, left));
        }
    }

    /**
     * The person opened the app. Also called from Rust, each time that the app comes to the front.
     */
    static synchronized void seen(Context context) {
        if (left(context) <= 0) {
            return;
        }
        prefs(context).edit().putBoolean("quiet", true).commit();
        ((AlarmManager) context.getSystemService(Context.ALARM_SERVICE))
                .cancel(broadcast(context, OVER));
        manager(context).cancel(NOTICE_ID);
    }

    /** The person doesn't want this call. The account is still closed, and the notice says so again. */
    static synchronized void decline(Context context) {
        if (left(context) > 0) {
            seen(context);
            GhalbolBootReceiver.postStoppedNotice(context);
        }
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (SILENCE.equals(intent.getAction())) {
            decline(context);
        } else if (OVER.equals(intent.getAction())
                && !prefs(context).getBoolean("quiet", false)
                && !GhalbolOnlineService.isWanted()) {
            prefs(context).edit().putBoolean("quiet", true).commit();
            manager(context).cancel(NOTICE_ID);
            GhalbolBootReceiver.postMissedCallNotice(context);
        }
    }

    private static Notification notice(Context context, long left) {
        String title = GhalbolBootReceiver.text(context, "notify_incoming_call", "Incoming call");
        String open = GhalbolBootReceiver.text(context, "notify_open_app", "Open GhalBol");
        String decline = GhalbolBootReceiver.text(context, "decline", "Decline");
        boolean hushed = prefs(context).getBoolean("hushed", false);
        NotificationChannel channel =
                new NotificationChannel(CHANNEL_ID, title, NotificationManager.IMPORTANCE_HIGH);
        // This address stands for whatever ringtone the person has chosen, now or later.
        channel.setSound(
                Settings.System.DEFAULT_RINGTONE_URI,
                new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                        .build());
        channel.enableVibration(true);
        channel.setVibrationPattern(GhalbolCallActivity.VIBRATION);
        manager(context).createNotificationChannel(channel);
        // Android ends the ringtone when the notice moves to a channel without a sound.
        String channelId = hushed ? GhalbolCallActivity.silentChannel(context, title) : CHANNEL_ID;

        int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
        PendingIntent app =
                PendingIntent.getActivity(
                        context, NOTICE_ID, GhalbolCallActivity.toApp(context), flags);
        Intent page = new Intent(context, GhalbolCallActivity.class);
        page.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_NO_USER_ACTION);
        page.putExtra("title", "GhalBol");
        page.putExtra("name", title);
        page.putExtra("closed", new String[] {open, decline});
        Notification notice =
                new Notification.Builder(context, channelId)
                        .setSmallIcon(android.R.drawable.sym_call_incoming)
                        .setContentTitle(title)
                        .setContentText(open)
                        .setCategory(Notification.CATEGORY_CALL)
                        .setGroup(GhalbolCallActivity.NOTICE_GROUP)
                        .setVisibility(Notification.VISIBILITY_PUBLIC)
                        // The next signal for the same call must not start the ringtone anew.
                        .setOnlyAlertOnce(true)
                        .setOngoing(true)
                        .setTimeoutAfter(left)
                        .setContentIntent(app)
                        .addAction(
                                new Notification.Action.Builder(
                                                null, decline, broadcast(context, SILENCE))
                                        .build())
                        .addAction(new Notification.Action.Builder(null, open, app).build())
                        .setFullScreenIntent(
                                PendingIntent.getActivity(context, NOTICE_ID + 1, page, flags), true)
                        .build();
        // Again and again, until the notice goes.
        notice.flags |= Notification.FLAG_INSISTENT;
        return notice;
    }

    private static PendingIntent broadcast(Context context, String action) {
        return PendingIntent.getBroadcast(
                context,
                0,
                new Intent(context, GhalbolClosedCall.class).setAction(action),
                PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences("ghalbol_closed_call", Context.MODE_PRIVATE);
    }

    private static NotificationManager manager(Context context) {
        return (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
    }
}
