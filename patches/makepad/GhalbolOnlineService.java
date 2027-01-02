package dev.makepad.android;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;

/**
 * Keeps the app's process, and with it the connection for messages and calls, while the app is not
 * on the screen. Runs from unlock to log out, with a quiet notice that says so. The work itself
 * stays in Rust: this class only tells Android that the process is in use.
 *
 * <p>During a call it also holds the microphone, which Android otherwise silences as soon as
 * another app is in front.
 */
public final class GhalbolOnlineService extends Service {
    private static final String CHANNEL_ID = "ghalbol_online";
    private static final int NOTICE_ID = 71003;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    // Only touched on the main thread.
    private static GhalbolOnlineService sRunning;
    private static boolean sWanted;
    private static boolean sInCall;
    private static boolean sConnected = true;

    // ---- Called from Rust on any thread ----

    /**
     * Android allows the start only while the app is on the screen, as it is at unlock, and shortly
     * after a restart of the phone, an update or a wake-up signal.
     */
    public static void start(Context context) {
        final Context app = context.getApplicationContext();
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        sWanted = true;
                        try {
                            if (sRunning != null) {
                                sRunning.show();
                                return;
                            }
                        } catch (RuntimeException e) {
                            // Started anew by Android without a window, it may not show itself.
                            android.util.Log.w("ghalbol", "background service: " + e);
                            return;
                        }
                        Intent service = new Intent(app, GhalbolOnlineService.class);
                        service.putExtra("online", true);
                        try {
                            app.startForegroundService(service);
                        } catch (RuntimeException e) {
                            // The app left the screen meanwhile. It works on without the service
                            // until Android needs the memory.
                            android.util.Log.w("ghalbol", "background service: " + e);
                        }
                    }
                });
    }

    public static void stop() {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        sWanted = false;
                        if (sRunning != null) {
                            sRunning.end();
                        }
                    }
                });
    }

    /** From unlock to log out. Only on the main thread. */
    static boolean isWanted() {
        return sWanted;
    }

    /** Android may have refused it when the alarm opened the account. Only on the main thread. */
    static void startIfMissing(Context context) {
        if (sWanted && sRunning == null) {
            start(context);
        }
    }

    public static void setInCall(final boolean inCall) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        sInCall = inCall;
                        if (sRunning != null) {
                            sRunning.show();
                        }
                    }
                });
    }

    /** The notice says "on" only while messages and calls really can come. */
    public static void setConnected(final boolean connected) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        sConnected = connected;
                        if (sRunning != null) {
                            NotificationManager nm =
                                    (NotificationManager)
                                            sRunning.getSystemService(NOTIFICATION_SERVICE);
                            nm.notify(NOTICE_ID, sRunning.notice());
                        }
                    }
                });
    }

    // ---- The service ----

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null || !intent.getBooleanExtra("online", false)) {
            // Android ended the process for memory and has started a new one for us. The identity
            // is locked now, so nothing arrives: say so instead of claiming to be on. On a device
            // that doesn't ask for the password it opens again, and `start` finds this service.
            sRunning = this;
            GhalbolStart.open(
                    this,
                    new GhalbolStart.Done() {
                        @Override
                        public void done(boolean open) {
                            if (!open && !sWanted) {
                                GhalbolBootReceiver.postStoppedNotice(GhalbolOnlineService.this);
                                end();
                            }
                        }
                    });
            return START_STICKY;
        }
        sRunning = this;
        // Android asks for the notice after every start, also when a log out came in between.
        show();
        if (!sWanted) {
            end();
            return START_NOT_STICKY;
        }
        return START_STICKY;
    }

    /** Forget this one at once: a new unlock must start another, not count on it. */
    private void end() {
        sRunning = null;
        stopForeground(true);
        stopSelf();
    }

    @Override
    public void onDestroy() {
        if (sRunning == this) {
            sRunning = null;
        }
        super.onDestroy();
    }

    private void show() {
        Notification notice = notice();
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            startForeground(NOTICE_ID, notice);
            return;
        }
        int base = Build.VERSION.SDK_INT >= 34 ? ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING : 0;
        if (sInCall) {
            try {
                startForeground(NOTICE_ID, notice, base | ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE);
                return;
            } catch (RuntimeException e) {
                // No microphone permission, or the call began without a page of ours in front.
                android.util.Log.w("ghalbol", "microphone in the background: " + e);
            }
        }
        try {
            startForeground(NOTICE_ID, notice, base);
        } catch (RuntimeException e) {
            android.util.Log.w("ghalbol", "background service: " + e);
            stopSelf();
        }
    }

    private Notification notice() {
        NotificationManager nm = (NotificationManager) getSystemService(NOTIFICATION_SERVICE);
        String text =
                GhalbolBootReceiver.text(
                        this,
                        "notify_on",
                        "GhalBol is on \u2014 you can receive messages and calls");
        String title =
                sConnected
                        ? text
                        : GhalbolBootReceiver.text(
                                this,
                                "err_network",
                                "Could not reach the GhalBol network.");
        // No sound and no mark on the app's icon: this notice is always there.
        NotificationChannel channel =
                new NotificationChannel(CHANNEL_ID, text, NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        nm.createNotificationChannel(channel);
        Notification.Builder b =
                new Notification.Builder(this, CHANNEL_ID)
                        .setSmallIcon(android.R.drawable.stat_notify_chat)
                        .setContentTitle(title)
                        .setCategory(Notification.CATEGORY_SERVICE)
                        .setOngoing(true)
                        .setShowWhen(false);
        Intent app = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (app != null) {
            app.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
            b.setContentIntent(
                    PendingIntent.getActivity(
                            this,
                            NOTICE_ID,
                            app,
                            PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE));
        }
        return b.build();
    }
}
