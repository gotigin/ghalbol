package dev.makepad.android;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Parcel;

/**
 * The link to Google Play that the app was installed from. The invitation page on ghalbol.com puts the
 * invitation into it, so that a new person need not look for it again.
 *
 * <p>Google Play is asked directly, as its Install Referrer library does, so the app needs no library
 * of Google's. Phones without Google Play give no answer.
 */
public final class GhalbolInstallLink {
    private static final String PLAY = "com.android.vending";
    private static final String SERVICE =
            "com.google.android.finsky.externalreferrer.GetInstallReferrerService";
    private static final String ACTION =
            "com.google.android.finsky.BIND_GET_INSTALL_REFERRER_SERVICE";
    private static final String INTERFACE =
            "com.google.android.finsky.externalreferrer.IGetInstallReferrerService";
    private static final int GET_INSTALL_REFERRER = IBinder.FIRST_CALL_TRANSACTION;
    private static final long ANSWER_WITHIN_MS = 30 * 1000;

    private static volatile String sReferrer = "";

    // ---- Called from Rust on any thread ----

    public static void ask(Context context) {
        final Context app = context.getApplicationContext();
        final Handler main = new Handler(Looper.getMainLooper());
        main.post(
                new Runnable() {
                    @Override
                    public void run() {
                        new Asking(app, main).start();
                    }
                });
    }

    /** What Google Play answered, or nothing. */
    public static String referrer() {
        return sReferrer;
    }

    // ---- Google Play ----

    /** One question. Lives on the main thread, and ends with the answer or after a while. */
    private static final class Asking implements ServiceConnection {
        private final Context app;
        private final Handler main;
        private boolean ended;

        private final Runnable end =
                new Runnable() {
                    @Override
                    public void run() {
                        if (ended) {
                            return;
                        }
                        ended = true;
                        main.removeCallbacks(end);
                        app.unbindService(Asking.this);
                    }
                };

        Asking(Context app, Handler main) {
            this.app = app;
            this.main = main;
        }

        void start() {
            Intent service = new Intent(ACTION).setComponent(new ComponentName(PLAY, SERVICE));
            boolean bound = false;
            try {
                bound = app.bindService(service, this, Context.BIND_AUTO_CREATE);
            } catch (SecurityException e) {
                android.util.Log.i("ghalbol", "install link: " + e);
            }
            if (bound) {
                main.postDelayed(end, ANSWER_WITHIN_MS);
            } else {
                android.util.Log.i("ghalbol", "install link: no Google Play");
                end.run();
            }
        }

        @Override
        public void onServiceConnected(ComponentName name, final IBinder service) {
            // Google Play may take its time.
            new Thread("install-link") {
                @Override
                public void run() {
                    try {
                        sReferrer = askPlay(service, app.getPackageName());
                    } catch (Exception e) {
                        android.util.Log.i("ghalbol", "install link: " + e);
                    }
                    main.post(end);
                }
            }.start();
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            end.run();
        }
    }

    private static String askPlay(IBinder service, String packageName)
            throws android.os.RemoteException {
        Bundle about = new Bundle();
        about.putString("package_name", packageName);
        Parcel question = Parcel.obtain();
        Parcel answer = Parcel.obtain();
        try {
            question.writeInterfaceToken(INTERFACE);
            question.writeInt(1);
            about.writeToParcel(question, 0);
            service.transact(GET_INSTALL_REFERRER, question, answer, 0);
            answer.readException();
            Bundle found = answer.readInt() == 0 ? null : Bundle.CREATOR.createFromParcel(answer);
            String referrer = found == null ? null : found.getString("install_referrer");
            return referrer == null ? "" : referrer;
        } finally {
            question.recycle();
            answer.recycle();
        }
    }
}
