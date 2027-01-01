package dev.makepad.android;

import android.app.ActivityManager;
import android.app.ApplicationExitInfo;
import android.app.NotificationManager;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.service.notification.StatusBarNotification;

/**
 * The app has stopped although the person did not log out: open it again, as far as Android lets us.
 *
 * <p>Android starts the service anew after it ended the app, but not on every phone and not every time.
 * So the alarm of {@link GhalbolBattery}, which outlives the app, looks too. Only "Force stop", and the
 * phones that close an app in the same way, take the alarm along: then nothing of ours runs until the
 * person opens the app, which tells them for how long it was off.
 */
public final class GhalbolOff extends BroadcastReceiver {
    private static final String PREFS = "ghalbol_off";
    /** When the open account was last known to run. Missing: nobody expects messages here. */
    private static final String ALIVE = "alive";
    /** Updated from a version that did not note {@link #ALIVE}, and not opened since. */
    private static final String UPDATED = "updated";
    /** For a paused app to ask for what waits. The phone stays awake as long. */
    private static final long LOOK_FOR_MS = 10 * 1000;

    // ---- Called from Rust on any thread ----

    /**
     * The account was opened. Answers "from, to, why" if it had been off before without a log out, or
     * nothing. In milliseconds since 1970; why: {@code problem}, {@code restart} or {@code closed}.
     */
    public static String opened(Context context) {
        long now = System.currentTimeMillis();
        long from = prefs(context).getLong(ALIVE, 0);
        alive(context);
        if (from <= 0 || from >= now) {
            return "";
        }
        String why = startedAnew(context, from, now) ? "restart" : "closed";
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            ApplicationExitInfo end = firstEnd(context, from);
            if (end != null) {
                from = end.getTimestamp();
                if (isProblem(end.getReason())) {
                    why = "problem";
                }
            }
        }
        return from + "\t" + now + "\t" + why;
    }

    /** Logged out: from now on it is off because the person wants it so. */
    public static void forget(Context context) {
        prefs(context).edit().clear().putLong(ALIVE, 0).apply();
    }

    /** The app leaves the screen. Without the password it is as off as before, and its notice was taken away. */
    public static void leftClosed(Context context) {
        final Context app = context.getApplicationContext();
        new Handler(Looper.getMainLooper())
                .post(
                        new Runnable() {
                            @Override
                            public void run() {
                                if (isExpected(app) && !GhalbolOnlineService.isWanted()) {
                                    GhalbolBootReceiver.postStoppedNotice(app, true);
                                }
                            }
                        });
    }

    // ---- From our other classes ----

    /** The update closed the app, and only the password opens it. Not news to who had logged out. */
    static void closedByUpdate(Context context) {
        if (!prefs(context).contains(ALIVE)) {
            prefs(context).edit().putBoolean(UPDATED, true).apply();
        }
    }

    /** The person wants it off: no notice after a restart or an update. */
    static boolean isLoggedOut(Context context) {
        SharedPreferences prefs = prefs(context);
        return prefs.contains(ALIVE) && prefs.getLong(ALIVE, 0) == 0;
    }

    static void alive(Context context) {
        prefs(context).edit().putLong(ALIVE, System.currentTimeMillis()).apply();
    }

    /**
     * In the process of the alarm: if the app's own process is gone, a new one looks what to do. Also if
     * Android has put it aside as one that does nothing: so it is without our service, and then it is
     * paused, and nothing else would end that.
     */
    static void lookFor(Context context) {
        ActivityManager am = (ActivityManager) context.getSystemService(Context.ACTIVITY_SERVICE);
        java.util.List<ActivityManager.RunningAppProcessInfo> running = am.getRunningAppProcesses();
        if (running == null) {
            return;
        }
        for (ActivityManager.RunningAppProcessInfo process : running) {
            if (context.getPackageName().equals(process.processName)
                    && process.importance
                            < ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED) {
                // Also when the phone has paused it. A question to a paused app could end it.
                return;
            }
        }
        context.sendBroadcast(new Intent(context, GhalbolOff.class));
    }

    // ---- The process is new, or was put aside ----

    @Override
    public void onReceive(final Context context, Intent intent) {
        if (GhalbolOnlineService.isWanted()) {
            lookAtConnections(context);
            return;
        }
        if (!isExpected(context) || isTold(context)) {
            return;
        }
        final PendingResult result = goAsync();
        GhalbolStart.open(
                context,
                new GhalbolStart.Done() {
                    @Override
                    public void done(boolean open) {
                        if (!open) {
                            GhalbolBootReceiver.postWaitingNotice(context);
                        }
                        result.finish();
                    }
                });
    }

    private void lookAtConnections(Context context) {
        GhalbolOnlineService.startIfMissing(context);
        GhalbolWake.woken();
        final PendingResult result = goAsync();
        new Handler(Looper.getMainLooper())
                .postDelayed(
                        new Runnable() {
                            @Override
                            public void run() {
                                result.finish();
                            }
                        },
                        LOOK_FOR_MS);
    }

    private static boolean isTold(Context context) {
        NotificationManager nm =
                (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
        for (StatusBarNotification notice : nm.getActiveNotifications()) {
            if (notice.getId() == GhalbolBootReceiver.UNLOCK_NOTIFICATION_ID) {
                return true;
            }
        }
        return false;
    }

    private static boolean isExpected(Context context) {
        SharedPreferences prefs = prefs(context);
        return prefs.getLong(ALIVE, 0) > 0 || prefs.getBoolean(UPDATED, false);
    }

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    // ---- Why ----

    /** The phone was restarted or the app updated since. */
    private static boolean startedAnew(Context context, long since, long now) {
        if (now - SystemClock.elapsedRealtime() > since) {
            return true;
        }
        try {
            return context.getPackageManager().getPackageInfo(context.getPackageName(), 0).lastUpdateTime
                    > since;
        } catch (PackageManager.NameNotFoundException e) {
            return false;
        }
    }

    /** The end of the process that had the account open. Later ones only showed a notice. */
    @android.annotation.TargetApi(Build.VERSION_CODES.R)
    private static ApplicationExitInfo firstEnd(Context context, long since) {
        ActivityManager am = (ActivityManager) context.getSystemService(Context.ACTIVITY_SERVICE);
        ApplicationExitInfo first = null;
        try {
            for (ApplicationExitInfo end : am.getHistoricalProcessExitReasons(null, 0, 0)) {
                if (context.getPackageName().equals(end.getProcessName())
                        && end.getTimestamp() >= since
                        && (first == null || end.getTimestamp() < first.getTimestamp())) {
                    first = end;
                }
            }
        } catch (RuntimeException e) {
            android.util.Log.i("ghalbol", "why the app ended: " + e);
        }
        return first;
    }

    @android.annotation.TargetApi(Build.VERSION_CODES.R)
    private static boolean isProblem(int reason) {
        return reason == ApplicationExitInfo.REASON_CRASH
                || reason == ApplicationExitInfo.REASON_CRASH_NATIVE
                || reason == ApplicationExitInfo.REASON_ANR
                || reason == ApplicationExitInfo.REASON_INITIALIZATION_FAILURE;
    }
}
