package dev.makepad.android;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.IBinder;
import android.os.Parcel;
import android.os.RemoteException;
import java.util.concurrent.ArrayBlockingQueue;
import java.util.concurrent.BlockingQueue;
import java.util.concurrent.TimeUnit;

/**
 * Whether Google Play has a newer version of the app for this person. Play counts a release that is
 * given out step by step only once it is this phone's turn.
 *
 * <p>Google Play is asked directly, as its In-App Updates library does, so the app needs no library of
 * Google's. The app downloads and installs nothing: a tap opens its page in Google Play.
 *
 * <p>Only for a copy that Google Play installed. Others ask ghalbol.com, see update_check.rs.
 */
public final class GhalbolUpdate {
    private static final String PLAY = "com.android.vending";
    private static final String ACTION = "com.google.android.play.core.install.BIND_UPDATE_SERVICE";
    private static final String SERVICE =
            "com.google.android.play.core.appupdate.protocol.IAppUpdateService";
    private static final String CALLBACK =
            "com.google.android.play.core.appupdate.protocol.IAppUpdateServiceCallback";
    // Both have the number 1 in Google's interface files, and those count from the first call.
    private static final int REQUEST_UPDATE_INFO = IBinder.FIRST_CALL_TRANSACTION + 1;
    private static final int ON_UPDATE_RESULT = IBinder.FIRST_CALL_TRANSACTION + 1;
    /** The version of Google's library whose way of asking this is. */
    private static final int LIBRARY_VERSION = 11004;
    private static final int UPDATE_AVAILABLE = 2;
    private static final long ANSWER_WITHIN_S = 30;

    /** Whether Google Play installed this copy, or the update to it. */
    public static boolean fromPlay(Context context) {
        return PLAY.equals(
                context.getPackageManager().getInstallerPackageName(context.getPackageName()));
    }

    /**
     * The version code of the newer version, 0 if there is none, or minus the error number if Google
     * Play gave no answer. Waits for the answer, so never on the main thread.
     */
    public static int newerCode(Context context) throws InterruptedException {
        final Context app = context.getApplicationContext();
        final BlockingQueue<Integer> answer = new ArrayBlockingQueue<>(1);
        ServiceConnection connection =
                new ServiceConnection() {
                    @Override
                    public void onServiceConnected(ComponentName name, IBinder play) {
                        try {
                            ask(play, app, answer);
                        } catch (Exception e) {
                            android.util.Log.i("ghalbol", "update: " + e);
                            answer.offer(-1);
                        }
                    }

                    @Override
                    public void onServiceDisconnected(ComponentName name) {
                        answer.offer(-1);
                    }
                };
        try {
            Intent service = new Intent(ACTION).setPackage(PLAY);
            if (!app.bindService(service, connection, Context.BIND_AUTO_CREATE)) {
                return -1;
            }
            Integer code = answer.poll(ANSWER_WITHIN_S, TimeUnit.SECONDS);
            return code == null ? -1 : code;
        } catch (SecurityException e) {
            return -1;
        } finally {
            // Also after a refused bind; Android keeps the connection until then.
            app.unbindService(connection);
        }
    }

    private static void ask(IBinder play, Context app, final BlockingQueue<Integer> answer)
            throws Exception {
        Binder callback =
                new Binder() {
                    @Override
                    protected boolean onTransact(int code, Parcel data, Parcel reply, int flags)
                            throws RemoteException {
                        if (code != ON_UPDATE_RESULT) {
                            return super.onTransact(code, data, reply, flags);
                        }
                        data.enforceInterface(CALLBACK);
                        answer.offer(
                                read(data.readInt() == 0 ? null : Bundle.CREATOR.createFromParcel(data)));
                        return true;
                    }
                };
        callback.attachInterface(null, CALLBACK);
        String name = app.getPackageName();
        Bundle about = new Bundle();
        about.putInt("playcore.version.code", LIBRARY_VERSION);
        about.putString("package.name", name);
        about.putInt("app.version.code", app.getPackageManager().getPackageInfo(name, 0).versionCode);
        Parcel question = Parcel.obtain();
        try {
            question.writeInterfaceToken(SERVICE);
            question.writeString(name);
            question.writeInt(1);
            about.writeToParcel(question, 0);
            question.writeStrongBinder(callback);
            play.transact(REQUEST_UPDATE_INFO, question, null, IBinder.FLAG_ONEWAY);
        } finally {
            question.recycle();
        }
    }

    private static int read(Bundle found) {
        int error = found == null ? -1 : found.getInt("error.code", -1);
        if (error != 0) {
            return -Math.abs(error);
        }
        return found.getInt("update.availability") == UPDATE_AVAILABLE
                ? Math.max(found.getInt("version.code"), 0)
                : 0;
    }

    /** The app's page in Google Play. Without the package, a phone maker's own store could open. */
    public static void openStore(Context context) {
        Uri page = Uri.parse("market://details?id=" + context.getPackageName());
        context.startActivity(
                new Intent(Intent.ACTION_VIEW, page)
                        .setPackage(PLAY)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
    }
}
