package dev.makepad.android;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.Settings;
import android.service.notification.StatusBarNotification;

/**
 * What a tap on a notice opens. {@code incoming_call_android.rs} builds the notices.
 *
 * <p>Notices of messages and missed calls are bundled by the app itself. Android bundles several
 * notices of one app that has not done so, and a tap on that bundle only brings the app to the front,
 * with whatever chat was open last.
 */
final class GhalbolChatNotices {
    /** The chat that a tap opens; empty for the list of chats. Also read in Rust. */
    static final String CHAT = "com.ghalbol.chat";

    private static final String GROUP = "ghalbol_chats";

    private static final String CHANNEL = "ghalbol_messages";
    /** Of versions up to 1.3.0. It never vibrated, and an app can't change that afterwards. */
    private static final String OLD_CHANNEL = "ghalbol";

    private GhalbolChatNotices() {}

    /**
     * The channel of messages, missed calls and the reminder to unlock: with sound and vibration,
     * unless the person chose otherwise. Also called from Rust.
     */
    static synchronized String channel(Context context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            return CHANNEL;
        }
        NotificationManager manager = manager(context);
        String id = GhalbolSounds.channelId(context, false, CHANNEL);
        // Also gives Android leave to read a sound of the person's own.
        Uri chosen = GhalbolSounds.chosen(context, false);
        if (manager.getNotificationChannel(id) != null) {
            return id;
        }
        NotificationChannel old = manager.getNotificationChannel(OLD_CHANNEL);
        NotificationChannel channel =
                new NotificationChannel(
                        id,
                        "GhalBol",
                        old == null ? NotificationManager.IMPORTANCE_HIGH : old.getImportance());
        // Whoever took the sound away wants it quiet.
        boolean quiet = old != null && old.getSound() == null;
        channel.enableVibration(!quiet);
        if (old == null || Settings.System.DEFAULT_NOTIFICATION_URI.equals(old.getSound())) {
            // The phone's own sound is quiet and dull on some phones. The person can go back to it.
            channel.setSound(chosen, GhalbolSounds.use(false));
        } else {
            channel.setSound(old.getSound(), old.getAudioAttributes());
        }
        manager.createNotificationChannel(channel);
        if (old != null) {
            manager.deleteNotificationChannel(OLD_CHANNEL);
        }
        return id;
    }

    /** Another sound was chosen in the app: everything else stays as it is in {@code old}. */
    static synchronized void replace(Context context, NotificationChannel old, Uri sound) {
        int importance = old.getImportance();
        if (sound != null && importance != NotificationManager.IMPORTANCE_NONE) {
            // Below this Android plays no sound at all.
            importance = Math.max(importance, NotificationManager.IMPORTANCE_DEFAULT);
        }
        NotificationChannel channel =
                new NotificationChannel(
                        GhalbolSounds.channelId(context, false, CHANNEL), "GhalBol", importance);
        channel.enableVibration(old.shouldVibrate());
        channel.enableLights(old.shouldShowLights());
        channel.setShowBadge(old.canShowBadge());
        channel.setBypassDnd(old.canBypassDnd());
        channel.setLockscreenVisibility(old.getLockscreenVisibility());
        channel.setSound(sound, sound == null ? null : GhalbolSounds.use(false));
        manager(context).createNotificationChannel(channel);
        manager(context).deleteNotificationChannel(old.getId());
    }

    /**
     * Opens the app, and there {@code chat}. Null leaves the app as it is. The activity is asked for
     * by name: {@code context} is the whole app when Android started it without a window.
     */
    static PendingIntent opens(Context context, int id, String chat) {
        Intent launch =
                context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
        Intent app = new Intent();
        if (launch != null) {
            app.setComponent(launch.getComponent());
        }
        app.addFlags(
                Intent.FLAG_ACTIVITY_NEW_TASK
                        | Intent.FLAG_ACTIVITY_SINGLE_TOP
                        | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        if (chat != null) {
            app.putExtra(CHAT, chat);
        }
        return PendingIntent.getActivity(
                context, id, app, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
    }

    /** Shows the notice of a message or missed call, in the bundle with the others. */
    static synchronized void show(Context context, int id, Notification.Builder notice) {
        Notification built =
                notice.setGroup(GROUP)
                        .setGroupAlertBehavior(Notification.GROUP_ALERT_CHILDREN)
                        .build();
        manager(context).notify(id, built);
        bundle(context, id, built, new int[0]);
    }

    /** These are no longer news. */
    static synchronized void remove(Context context, int[] ids) {
        for (int id : ids) {
            manager(context).cancel(id);
        }
        bundle(context, 0, null, ids);
    }

    /** {@code gone}: taken away just now, which Android may not have done yet. */
    private static void bundle(Context context, int newId, Notification newest, int[] gone) {
        StatusBarNotification[] all = manager(context).getActiveNotifications();
        int[] ids = new int[all.length + 1];
        int count = 0;
        for (StatusBarNotification one : all) {
            int id = one.getId();
            boolean stays = id != newId;
            for (int other : gone) {
                stays &= id != other;
            }
            if (stays && GhalbolNoticeBundle.isOfChat(id)) {
                ids[count++] = id;
                newest = newest == null ? one.getNotification() : newest;
            }
        }
        if (newId != 0) {
            ids[count++] = newId;
        }
        ids = java.util.Arrays.copyOf(ids, count);
        if (count == 0) {
            manager(context).cancel(GhalbolNoticeBundle.ID);
            return;
        }
        // Also around a single one, which Android then shows alone.
        CharSequence text = newest.extras.getCharSequence(Notification.EXTRA_TEXT);
        Notification.Builder bundle =
                new Notification.Builder(context, newest.getChannelId())
                        .setSmallIcon(newest.getSmallIcon())
                        .setContentTitle("GhalBol")
                        .setContentText(text)
                        .setContentIntent(
                                GhalbolNoticeBundle.isOneChat(ids)
                                        ? newest.contentIntent
                                        : opens(context, GhalbolNoticeBundle.ID, ""))
                        .setGroup(GROUP)
                        .setGroupSummary(true)
                        .setGroupAlertBehavior(Notification.GROUP_ALERT_CHILDREN)
                        .setAutoCancel(true);
        manager(context).notify(GhalbolNoticeBundle.ID, bundle.build());
    }

    /**
     * Android had ended the app and makes its window again, with the intent that opened the first one:
     * an old tap. A new one comes right after this, in {@code onNewIntent}.
     */
    static void windowMade(Activity window, Bundle saved) {
        if (saved != null && window.getIntent() != null) {
            window.getIntent().removeExtra(CHAT);
        }
    }

    private static NotificationManager manager(Context context) {
        return (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
    }
}
