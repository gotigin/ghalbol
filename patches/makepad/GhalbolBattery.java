package dev.makepad.android;

import android.app.Activity;
import android.app.ActivityManager;
import android.app.AlarmManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.PowerManager;
import android.os.SystemClock;
import android.provider.Settings;

/**
 * What the phone's power saving means for the app: whether the app may run while nobody looks at
 * it, the page where that is set, and an alarm that has the connections checked, because a phone
 * that sleeps or pauses the app does not say so.
 */
public final class GhalbolBattery extends BroadcastReceiver {
    /**
     * Fewer than ten times an hour, which Google counts as reasonable, and often enough for most
     * networks to keep a quiet connection.
     */
    private static final long CHECK_EVERY_MS = 7 * 60 * 1000;

    private static final long CHECK_TAKES_MS = 10 * 1000;

    private static PowerManager.WakeLock sAwake;
    private static long sAwakeUntil;
    /** False in a process that Android started only for the alarm: Rust isn't there. */
    private static volatile boolean sChecking;

    private static native void checkConnections();

    // ---- Called from Rust on any thread ----

    /** Leave the processor on for {@code ms}. Ends by itself. */
    public static synchronized void keepAwake(Context context, int ms) {
        long until = SystemClock.elapsedRealtime() + ms;
        if (until <= sAwakeUntil) {
            return;
        }
        if (sAwake == null) {
            PowerManager power = (PowerManager) context.getSystemService(Context.POWER_SERVICE);
            sAwake = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "ghalbol:arrival");
            sAwake.setReferenceCounted(false);
        }
        sAwake.acquire(ms);
        sAwakeUntil = until;
    }

    public static void setChecking(Context context, boolean on) {
        Context app = context.getApplicationContext();
        sChecking = on;
        if (on) {
            next(app);
        } else {
            alarms(app).cancel(alarm(app));
        }
    }

    /** 1: left out of Android's battery saving. 2: the person or the phone forbade the background. */
    public static int state(Context context) {
        PowerManager power = (PowerManager) context.getSystemService(Context.POWER_SERVICE);
        int state = power.isIgnoringBatteryOptimizations(context.getPackageName()) ? 1 : 0;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            ActivityManager am =
                    (ActivityManager) context.getSystemService(Context.ACTIVITY_SERVICE);
            if (am.isBackgroundRestricted()) {
                state |= 2;
            }
        }
        return state;
    }

    /**
     * Open the first of the pages that this phone has.
     *
     * @param maker the page of the phone's maker first: Android's own setting is fine already
     */
    public static void openSettings(final Activity activity, final boolean maker) {
        activity.runOnUiThread(
                new Runnable() {
                    @Override
                    public void run() {
                        if (maker && openMakerPage(activity)) {
                            return;
                        }
                        Uri app = Uri.parse("package:" + activity.getPackageName());
                        // The app's own battery page. Not in every version of Android.
                        Intent own = new Intent("android.settings.VIEW_ADVANCED_POWER_USAGE_DETAIL", app);
                        Intent list =
                                new Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS);
                        Intent details =
                                new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app);
                        if (maker || !(open(activity, own) || open(activity, list))) {
                            open(activity, details);
                        }
                    }
                });
    }

    // ---- The makers' pages ----

    /**
     * Pages where makers let a person allow an app to start by itself and run in the background.
     * None is documented by its maker, and they move with updates: each is only tried.
     */
    private static final String[][] MAKER_PAGES = {
        // vivo, iQOO
        {"com.vivo.abe", "com.vivo.applicationbehaviorengine.ui.ExcessivePowerManagerActivity"},
        {"com.vivo.permissionmanager", ".activity.BgStartUpManagerActivity"},
        {"com.iqoo.secure", ".ui.phoneoptimize.BgStartUpManager"},
        {"com.iqoo.secure", ".ui.phoneoptimize.AddWhiteListActivity"},
        // Xiaomi, Redmi, Poco
        {"com.miui.powerkeeper", ".ui.HiddenAppsConfigActivity"},
        {"com.miui.securitycenter", "com.miui.permcenter.autostart.AutoStartManagementActivity"},
        // Oppo, Realme, OnePlus
        {"com.coloros.safecenter", ".permission.startup.StartupAppListActivity"},
        {"com.coloros.safecenter", ".startupapp.StartupAppListActivity"},
        {"com.oppo.safe", ".permission.startup.StartupAppListActivity"},
        {"com.oneplus.security", ".chainlaunch.view.ChainLaunchAppListActivity"},
        // Huawei, Honor
        {"com.huawei.systemmanager", ".startupmgr.ui.StartupNormalAppListActivity"},
        {"com.huawei.systemmanager", ".optimize.process.ProtectActivity"},
        // Samsung
        {"com.samsung.android.lool", "com.samsung.android.sm.ui.battery.BatteryActivity"},
        {"com.samsung.android.sm", ".ui.battery.BatteryActivity"},
        // Asus
        {"com.asus.mobilemanager", ".MainActivity"},
    };

    private static boolean openMakerPage(Activity activity) {
        for (String[] page : MAKER_PAGES) {
            String name = page[1].startsWith(".") ? page[0] + page[1] : page[1];
            Intent intent = new Intent().setComponent(new ComponentName(page[0], name));
            // Xiaomi's page shows the settings of the app that these name.
            intent.putExtra("package_name", activity.getPackageName());
            intent.putExtra(
                    "package_label", activity.getApplicationInfo().loadLabel(activity.getPackageManager()));
            if (open(activity, intent)) {
                return true;
            }
        }
        return false;
    }

    private static boolean open(Activity activity, Intent intent) {
        try {
            activity.startActivity(intent);
            return true;
        } catch (RuntimeException e) {
            // Not there on this phone, or closed to other apps.
            return false;
        }
    }

    // ---- The alarm ----

    @Override
    public void onReceive(Context context, Intent intent) {
        if (!sChecking) {
            return;
        }
        keepAwake(context, (int) CHECK_TAKES_MS);
        next(context.getApplicationContext());
        checkConnections();
    }

    private static void next(Context app) {
        alarms(app)
                .setAndAllowWhileIdle(
                        AlarmManager.ELAPSED_REALTIME_WAKEUP,
                        SystemClock.elapsedRealtime() + CHECK_EVERY_MS,
                        alarm(app));
    }

    private static AlarmManager alarms(Context app) {
        return (AlarmManager) app.getSystemService(Context.ALARM_SERVICE);
    }

    private static PendingIntent alarm(Context app) {
        Intent intent = new Intent(app, GhalbolBattery.class);
        intent.addFlags(Intent.FLAG_RECEIVER_FOREGROUND);
        return PendingIntent.getBroadcast(
                app, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }
}
