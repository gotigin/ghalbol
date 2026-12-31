package dev.makepad.android;

import android.app.AlarmManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Person;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.service.notification.StatusBarNotification;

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
    /** Android took the notice away, because its time was up. */
    private static final String GONE = "dev.makepad.android.GONE";

    /** Our mailbox gives a signal for a call half a minute to arrive, and one for a message a day. */
    private static final long CALL_LASTS_S = 60;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    /** The phone froze this process while it rang: see {@link #watchForFreezing}. */
    private static volatile boolean sFrozen = false;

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
        if (GhalbolClosedCallTimes.another(
                now, since, prefs.getLong("last", 0), prefs.getBoolean("quiet", false))) {
            since = now;
            prefs.edit()
                    .putLong("since", now)
                    .putLong("last", now)
                    .putBoolean("quiet", false)
                    .putBoolean("hushed", false)
                    .commit();
            // The call stands alone: next to it, "GhalBol is off" came first on Android 16.
            manager(context).cancel(GhalbolBootReceiver.UNLOCK_NOTIFICATION_ID);
            // The notice of the call before may still be there, and a changed notice doesn't ring.
            manager(context).cancel(NOTICE_ID);
            manager(context).notify(NOTICE_ID, notice(context, left(context)));
        } else {
            // The notice stays untouched: posted again, it loses its ringtone.
            prefs.edit().putLong("last", now).commit();
            if (left(context) > 0 && sFrozen) {
                // Nobody will wake us when the ringing ends, not even {@link #GONE}. So say it now.
                GhalbolBootReceiver.postMissedCallNotice(context, true);
            }
        }
        watchForFreezing();
        if (left(context) > 0) {
            lookAgain(context, now, GhalbolClosedCallTimes.end(since, now));
        }
    }

    /**
     * Whether something due in a second runs only much later, with the next signal. Stock Android waits
     * ten seconds before it freezes, longer than from one signal to the next, and wakes the app for its
     * alarms. A vivo does neither.
     */
    private static void watchForFreezing() {
        final long due = SystemClock.elapsedRealtime() + 1000;
        MAIN.postDelayed(
                new Runnable() {
                    @Override
                    public void run() {
                        if (SystemClock.elapsedRealtime() - due > 1500) {
                            sFrozen = true;
                        }
                    }
                },
                1000);
    }

    /** Come back when the ringing may be over. Replaces the alarm set before. */
    private static void lookAgain(Context context, long now, long end) {
        ((AlarmManager) context.getSystemService(Context.ALARM_SERVICE))
                .setAndAllowWhileIdle(
                        AlarmManager.ELAPSED_REALTIME_WAKEUP,
                        SystemClock.elapsedRealtime() + GhalbolClosedCallTimes.look(now, end),
                        broadcast(context, OVER));
    }

    /**
     * For how many more milliseconds it rings at most. The alarm {@link #OVER} may end it earlier, but
     * Android may let that one wait, or the maker's battery saver may delete it. So the notice also has
     * a time of its own, see {@link GhalbolClosedCallTimes#notice}, and {@link #GONE} tells when it went.
     */
    static long left(Context context) {
        SharedPreferences prefs = prefs(context);
        long passed = System.currentTimeMillis() - prefs.getLong("since", 0);
        if (passed < 0 || prefs.getBoolean("quiet", false)) {
            return 0;
        }
        return GhalbolClosedCallTimes.AT_MOST - passed;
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
            GhalbolBootReceiver.postStoppedNotice(context, true);
        }
    }

    /** If it rang long enough, and nobody opened the app, the call is missed. */
    private static synchronized void over(Context context) {
        SharedPreferences prefs = prefs(context);
        long since = prefs.getLong("since", 0);
        if (since == 0 || prefs.getBoolean("quiet", false) || GhalbolOnlineService.isWanted()) {
            return;
        }
        long now = System.currentTimeMillis();
        long last = prefs.getLong("last", 0);
        long end = GhalbolClosedCallTimes.end(since, last);
        // `now < last`: the phone's clock was set back.
        if (last <= now && now < end) {
            lookAgain(context, now, end);
            return;
        }
        missed(context);
    }

    /** The notice went by itself. Mostly that is the end; if another call came meanwhile, it rings on. */
    private static synchronized void gone(Context context) {
        SharedPreferences prefs = prefs(context);
        long since = prefs.getLong("since", 0);
        if (since == 0 || prefs.getBoolean("quiet", false) || GhalbolOnlineService.isWanted()) {
            return;
        }
        for (StatusBarNotification notice : manager(context).getActiveNotifications()) {
            if (notice.getId() == NOTICE_ID) {
                // Held back until the next call, which rings already. Posted again, it would fall silent.
                return;
            }
        }
        long now = System.currentTimeMillis();
        long last = prefs.getLong("last", 0);
        if (GhalbolClosedCallTimes.overWithNotice(now, since, last)) {
            missed(context);
            return;
        }
        manager(context).notify(NOTICE_ID, notice(context, left(context)));
        lookAgain(context, now, GhalbolClosedCallTimes.end(since, last));
    }

    private static void missed(Context context) {
        // Whatever comes now is a new call.
        prefs(context).edit().putLong("since", 0).commit();
        ((AlarmManager) context.getSystemService(Context.ALARM_SERVICE))
                .cancel(broadcast(context, OVER));
        manager(context).cancel(NOTICE_ID);
        GhalbolBootReceiver.postMissedCallNotice(context, false);
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        if (SILENCE.equals(intent.getAction())) {
            decline(context);
        } else if (OVER.equals(intent.getAction())) {
            over(context);
        } else if (GONE.equals(intent.getAction())) {
            gone(context);
        }
    }

    /** Another ringtone was chosen: the next call makes its own channel. */
    static void forgetChannels(Context context) {
        String now = GhalbolSounds.channelId(context, true, CHANNEL_ID);
        for (NotificationChannel channel : manager(context).getNotificationChannels()) {
            if (channel.getId().startsWith(CHANNEL_ID) && !channel.getId().equals(now)) {
                manager(context).deleteNotificationChannel(channel.getId());
            }
        }
    }

    private static Notification notice(Context context, long left) {
        String title = GhalbolBootReceiver.text(context, "notify_incoming_call", "Incoming call");
        String open = GhalbolBootReceiver.text(context, "notify_open_app", "Open GhalBol");
        String decline = GhalbolBootReceiver.text(context, "decline", "Decline");
        boolean hushed = prefs(context).getBoolean("hushed", false);
        String loud = GhalbolSounds.channelId(context, true, CHANNEL_ID);
        NotificationChannel channel =
                new NotificationChannel(loud, title, NotificationManager.IMPORTANCE_HIGH);
        channel.setSound(GhalbolSounds.chosen(context, true), GhalbolSounds.use(true));
        channel.enableVibration(true);
        channel.setVibrationPattern(GhalbolCallActivity.VIBRATION);
        manager(context).createNotificationChannel(channel);
        // Android ends the ringtone when the notice moves to a channel without a sound.
        String channelId = hushed ? GhalbolCallActivity.silentChannel(context, title) : loud;

        int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
        PendingIntent app =
                PendingIntent.getActivity(
                        context, NOTICE_ID, GhalbolCallActivity.toApp(context), flags);
        Intent page = new Intent(context, GhalbolCallActivity.class);
        page.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_NO_USER_ACTION);
        page.putExtra("title", "GhalBol");
        page.putExtra("name", title);
        page.putExtra("closed", new String[] {open, decline});
        PendingIntent silence = broadcast(context, SILENCE);
        Notification.Builder builder =
                new Notification.Builder(context, channelId)
                        .setSmallIcon(android.R.drawable.sym_call_incoming)
                        .setContentTitle(title)
                        .setContentText(open)
                        .setCategory(Notification.CATEGORY_CALL)
                        .setGroup(GhalbolCallActivity.NOTICE_GROUP)
                        .setVisibility(Notification.VISIBILITY_PUBLIC)
                        // Moved to the silent channel, it doesn't come up again.
                        .setOnlyAlertOnce(true)
                        .setOngoing(true)
                        .setTimeoutAfter(
                                GhalbolClosedCallTimes.notice(GhalbolClosedCallTimes.AT_MOST - left))
                        .setDeleteIntent(broadcast(context, GONE))
                        .setContentIntent(app)
                        .setFullScreenIntent(
                                PendingIntent.getActivity(context, NOTICE_ID + 1, page, flags), true);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            // Without this look, Android 16 rings at the volume of ordinary notices. Its "Answer" opens the app, as the text says.
            Person caller = new Person.Builder().setName(title).setImportant(true).build();
            builder.setStyle(Notification.CallStyle.forIncomingCall(caller, silence, app));
        } else {
            builder.addAction(new Notification.Action.Builder(null, decline, silence).build())
                    .addAction(new Notification.Action.Builder(null, open, app).build());
        }
        Notification notice = builder.build();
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
