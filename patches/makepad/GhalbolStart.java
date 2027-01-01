package dev.makepad.android;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;

/**
 * Opens the account in a new process that has no window: after a restart of the phone, an update, or
 * when Android had ended the app. Messages and calls arrive then; the window still asks for the
 * password, unless the person chose otherwise. Not after **Log out**.
 */
final class GhalbolStart {
    private GhalbolStart() {}

    interface Done {
        /** On the main thread. {@code open}: messages and calls arrive from now on. */
        void done(boolean open);
    }

    static void open(Context context, final Done done) {
        final Context app = context.getApplicationContext();
        new Thread(
                        new Runnable() {
                            @Override
                            public void run() {
                                final boolean open = GhalbolDeviceKey.isKept() && openHere(app);
                                new Handler(Looper.getMainLooper())
                                        .post(
                                                new Runnable() {
                                                    @Override
                                                    public void run() {
                                                        done.done(open);
                                                    }
                                                });
                            }
                        },
                        "ghalbol-start")
                .start();
    }

    private static boolean openHere(Context app) {
        try {
            System.loadLibrary("makepad");
            return openAccount(app);
        } catch (UnsatisfiedLinkError | RuntimeException e) {
            android.util.Log.w("ghalbol", "start without a window: " + e);
            return false;
        }
    }

    /** {@code app_ask_password.rs} */
    private static native boolean openAccount(Context app);
}
