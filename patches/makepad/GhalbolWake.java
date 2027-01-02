package dev.makepad.android;

import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Message;
import android.os.Messenger;
import java.util.UUID;

/**
 * The signal that wakes the app when the phone has paused it. Our mailbox asks Google's push service
 * for it; the signal is empty and only means "look at your connections". See background.rs.
 *
 * <p>Google Play services are asked directly for an address, in the way their web push works: that
 * needs neither Google's library in the app nor an account of ours. Phones without them get no
 * address, and everything else works as before.
 */
public final class GhalbolWake extends BroadcastReceiver {
    private static final String GMS = "com.google.android.gms";
    private static final String REGISTER = "com.google.android.c2dm.intent.REGISTER";
    private static final String PREFS = "ghalbol_wake";
    private static final long ANSWER_WITHIN_MS = 30 * 1000;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static volatile String sAddress = "";

    // ---- Called from Rust on any thread ----

    /** Ask for this phone's address. {@code key}: the only sender it is good for. */
    public static void register(Context context, final String key) {
        final Context app = context.getApplicationContext();
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        SharedPreferences prefs = prefs(app);
                        String id = prefs.getString("id", null);
                        if (id == null || !key.equals(prefs.getString("key", null))) {
                            id = UUID.randomUUID().toString();
                            prefs.edit().putString("id", id).putString("key", key).apply();
                        }
                        ask(app, id, key, false);
                    }
                });
    }

    /** Whether this phone has Google Play services, switched on. */
    public static boolean canWake(Context context) {
        try {
            return context.getPackageManager().getApplicationInfo(GMS, 0).enabled;
        } catch (PackageManager.NameNotFoundException e) {
            return false;
        }
    }

    /** The address that Google answered last, or nothing. */
    public static String address() {
        return sAddress;
    }

    /** After log out no signal may come any more. */
    public static void forget(Context context) {
        final Context app = context.getApplicationContext();
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        sAddress = "";
                        SharedPreferences prefs = prefs(app);
                        String id = prefs.getString("id", null);
                        String key = prefs.getString("key", null);
                        prefs.edit().clear().apply();
                        if (id != null && key != null) {
                            ask(app, id, key, true);
                        }
                    }
                });
    }

    // ---- In Rust ----

    private static native void addressKnown();

    /** Look at the connections now. Only where the account is open: the library is loaded then. */
    static native void woken();

    // ---- The signal ----

    @Override
    public void onReceive(final Context context, Intent intent) {
        String id = prefs(context).getString("id", null);
        // Without an id the person logged out, and Google was not reached to tell it.
        if (id == null || !subtype(id).equals(intent.getStringExtra("subtype"))) {
            return;
        }
        if (GhalbolOnlineService.isWanted()) {
            woken();
            // With the signal Android allows it.
            GhalbolOnlineService.startIfMissing(context);
        } else {
            // The process is new, and the identity locked: something waits for the password, unless
            // this device doesn't ask. Then opening the account fetches it.
            final boolean call = GhalbolClosedCall.isCall(intent);
            final PendingResult result = goAsync();
            GhalbolStart.open(
                    context,
                    new GhalbolStart.Done() {
                        @Override
                        public void done(boolean open) {
                            if (!open && call) {
                                GhalbolClosedCall.ring(context);
                            } else if (!open) {
                                GhalbolBootReceiver.postWaitingNotice(context);
                            }
                            result.finish();
                        }
                    });
        }
    }

    // ---- Google Play services ----

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
    }

    private static String subtype(String id) {
        return "wp:" + id;
    }

    private static void ask(final Context app, String id, String key, final boolean delete) {
        final Bundle about = new Bundle();
        about.putString("scope", "GCM");
        about.putString("sender", key);
        about.putString("subscription", key);
        about.putString("X-subscription", key);
        about.putString("subtype", subtype(id));
        about.putString("X-subtype", subtype(id));
        about.putString("kid", (delete ? "2:" : "0:") + id);
        if (delete) {
            about.putString("delete", "1");
        }
        final Asking asking = new Asking(app, about, delete);
        boolean bound = false;
        try {
            bound =
                    app.bindService(
                            new Intent(REGISTER).setPackage(GMS), asking, Context.BIND_AUTO_CREATE);
        } catch (SecurityException e) {
            android.util.Log.i("ghalbol", "wake-up signal: " + e);
        }
        if (bound) {
            MAIN.postDelayed(asking.end, ANSWER_WITHIN_MS);
        } else {
            android.util.Log.i("ghalbol", "wake-up signal: no Google Play services");
            asking.end.run();
        }
    }

    /** One question. Lives on the main thread, and ends with the answer or after a while. */
    private static final class Asking implements ServiceConnection {
        private final Context app;
        private final Bundle about;
        private final boolean delete;
        private boolean ended;

        final Runnable end =
                new Runnable() {
                    @Override
                    public void run() {
                        if (ended) {
                            return;
                        }
                        ended = true;
                        MAIN.removeCallbacks(end);
                        app.unbindService(Asking.this);
                    }
                };

        Asking(Context app, Bundle about, boolean delete) {
            this.app = app;
            this.about = about;
            this.delete = delete;
        }

        @Override
        public void onServiceConnected(ComponentName name, IBinder service) {
            Bundle data = new Bundle();
            data.putBoolean("oneWay", false);
            data.putString("pkg", app.getPackageName());
            data.putBundle("data", about);
            Message question = Message.obtain();
            question.what = 1;
            question.arg1 = 1;
            question.setData(data);
            question.replyTo =
                    new Messenger(
                            new Handler(Looper.getMainLooper()) {
                                @Override
                                public void handleMessage(Message answer) {
                                    answered(answer.getData().getBundle("data"));
                                }
                            });
            try {
                new Messenger(service).send(question);
            } catch (android.os.RemoteException e) {
                end.run();
            }
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            end.run();
        }

        private void answered(Bundle answer) {
            boolean late = ended;
            end.run();
            // "0:<id>:<address>"
            String all = answer == null ? null : answer.getString("registration_id");
            String[] parts = all == null ? new String[0] : all.split(":", 3);
            if (late || delete) {
                return;
            }
            if (parts.length != 3) {
                String error = answer == null ? "not supported" : answer.getString("error");
                android.util.Log.i("ghalbol", "wake-up signal: no address, " + error);
                return;
            }
            // A log out may have come first.
            if (!prefs(app).getString("id", "").equals(parts[1])) {
                return;
            }
            sAddress = parts[2];
            addressKnown();
        }
    }
}
