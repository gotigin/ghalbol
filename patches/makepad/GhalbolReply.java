package dev.makepad.android;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.RemoteInput;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.service.notification.StatusBarNotification;

/**
 * "Reply" on the notice of a new message. {@code incoming_call_android.rs} adds it to the notice;
 * what the person types comes back here and goes on to Rust, which sends it like any message.
 */
public final class GhalbolReply extends BroadcastReceiver {
    private static final String CHAT = "com.ghalbol.chat";
    private static final String NOTICE = "com.ghalbol.notice";
    private static final String TEXT = "text";

    private static native void send(String chat, String text);

    /** Called from Rust while it builds the notice. */
    static void addTo(Notification.Builder notice, Context context, int id, String chat, String label) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) {
            // Older ones only open an app from a button.
            return;
        }
        Intent intent = new Intent(context, GhalbolReply.class).putExtra(CHAT, chat).putExtra(NOTICE, id);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            // Android writes the text into it. Only this class can receive it.
            flags |= PendingIntent.FLAG_MUTABLE;
        }
        PendingIntent back = PendingIntent.getBroadcast(context, id, intent, flags);
        Notification.Action.Builder reply =
                new Notification.Action.Builder(null, label, back)
                        .addRemoteInput(new RemoteInput.Builder(TEXT).setLabel(label).build());
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            reply.setSemanticAction(Notification.Action.SEMANTIC_ACTION_REPLY);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            // Nobody writes in this person's name on a locked phone.
            reply.setAuthenticationRequired(true);
        }
        notice.addAction(reply.build());
    }

    /** Called from Rust when the app is locked: the notices stay, without a sound and without the field. */
    static void takeBack(Context context) {
        NotificationManager notices =
                (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N || notices == null) {
            return;
        }
        for (StatusBarNotification shown : notices.getActiveNotifications()) {
            Notification notice = shown.getNotification();
            if (!hasField(notice)) {
                continue;
            }
            Notification without =
                    Notification.Builder.recoverBuilder(context, notice)
                            .setOnlyAlertOnce(true)
                            .build();
            // Not with setActions(): the builder keeps the old buttons when the new list is empty.
            without.actions = null;
            notices.notify(shown.getTag(), shown.getId(), without);
        }
    }

    private static boolean hasField(Notification notice) {
        if (notice.actions != null) {
            for (Notification.Action action : notice.actions) {
                if (action.getRemoteInputs() != null) {
                    return true;
                }
            }
        }
        return false;
    }

    @Override
    public void onReceive(Context context, Intent intent) {
        Bundle typed = RemoteInput.getResultsFromIntent(intent);
        CharSequence text = typed == null ? null : typed.getCharSequence(TEXT);
        String chat = intent.getStringExtra(CHAT);
        if (text == null || chat == null) {
            return;
        }
        try {
            send(chat, text.toString());
        } catch (UnsatisfiedLinkError e) {
            // Android ended the app since and started it only for this: the account is locked.
            NotificationManager notices =
                    (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
            if (notices != null) {
                notices.cancel(intent.getIntExtra(NOTICE, 0));
            }
            GhalbolBootReceiver.postStoppedNotice(context);
        }
    }
}
