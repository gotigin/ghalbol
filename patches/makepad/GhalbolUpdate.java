package dev.makepad.android;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.IntentSender;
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
 * Whether Google Play has a newer version of the app for this person, and getting it. Play counts a release that is
 * given out step by step only once it is this phone's turn.
 *
 * <p>Google Play is asked directly, as its In-App Updates library does, so the app needs no library of
 * Google's. Google Play alone downloads and installs, as its rules demand; the app only starts that.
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
    // The numbers 1 and 2 in Google's interface files, which count from the first call.
    private static final int REQUEST_UPDATE_INFO = IBinder.FIRST_CALL_TRANSACTION + 1;
    private static final int COMPLETE_UPDATE = IBinder.FIRST_CALL_TRANSACTION + 2;
    private static final int ON_UPDATE_RESULT = IBinder.FIRST_CALL_TRANSACTION + 1;
    private static final int ON_COMPLETE_UPDATE = IBinder.FIRST_CALL_TRANSACTION + 2;
    /** The version of Google's library whose way of asking this is. */
    private static final int LIBRARY_VERSION = 11004;
    private static final int UPDATE_AVAILABLE = 2;
    /** An update that was started from the app and is not installed yet. */
    private static final int UPDATE_BEGUN = 3;
    /** Our number for Play's question; its answer shows in {@link #progress}. */
    private static final int QUESTION = 7301;
    public static final int DOWNLOADED = 101;
    public static final int SIZE_UNKNOWN = -1;
    public static final int NOT_BEGUN = -2;
    public static final int FAILED = -3;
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
        Bundle found = ask(context, REQUEST_UPDATE_INFO, ON_UPDATE_RESULT);
        int error = error(found);
        if (error != 0) {
            return -Math.abs(error);
        }
        int there = found.getInt("update.availability");
        return there == UPDATE_AVAILABLE || there == UPDATE_BEGUN
                ? Math.max(found.getInt("version.code"), 0)
                : 0;
    }

    /**
     * Google Play's own question over the app: update? After a yes it downloads while the app goes on.
     * False if Play does not offer that now.
     */
    public static boolean start(Context context) throws InterruptedException {
        Bundle found = ask(context, REQUEST_UPDATE_INFO, ON_UPDATE_RESULT);
        if (error(found) != 0) {
            return false;
        }
        // Without a download in the background: Play's own full page, which does everything.
        PendingIntent question = found.getParcelable("nonblocking.intent");
        if (question == null) {
            question = found.getParcelable("blocking.intent");
        }
        if (question == null || !(context instanceof Activity)) {
            return false;
        }
        try {
            ((Activity) context)
                    .startIntentSenderForResult(question.getIntentSender(), QUESTION, null, 0, 0, 0);
            return true;
        } catch (IntentSender.SendIntentException e) {
            android.util.Log.i("ghalbol", "update: " + e);
            return false;
        }
    }

    /**
     * How far the download is: 0 to 100 in hundredths, {@link #DOWNLOADED}, {@link #FAILED},
     * {@link #NOT_BEGUN}, or {@link #SIZE_UNKNOWN} while it waits to begin.
     */
    public static int progress(Context context) throws InterruptedException {
        Bundle found = ask(context, REQUEST_UPDATE_INFO, ON_UPDATE_RESULT);
        if (error(found) != 0) {
            return NOT_BEGUN;
        }
        switch (found.getInt("install.status")) {
            case 1: // waits
            case 3: // installs
                return SIZE_UNKNOWN;
            case 2: // downloads
                long whole = found.getLong("total.bytes.to.download");
                return whole <= 0
                        ? SIZE_UNKNOWN
                        : (int) Math.min(100, found.getLong("bytes.downloaded") * 100 / whole);
            case 11:
                return DOWNLOADED;
            case 5:
                return FAILED;
            default: // none, or the person stopped it
                return NOT_BEGUN;
        }
    }

    /** Google Play installs what it downloaded and starts the app again. 0, or the error number. */
    public static int finish(Context context) throws InterruptedException {
        return error(ask(context, COMPLETE_UPDATE, ON_COMPLETE_UPDATE));
    }

    private static int error(Bundle answer) {
        return answer == null ? -1 : answer.getInt("error.code", -1);
    }

    /** Google Play's answer, or null. */
    private static Bundle ask(Context context, final int what, final int answeredBy)
            throws InterruptedException {
        final Context app = context.getApplicationContext();
        final BlockingQueue<Bundle> answer = new ArrayBlockingQueue<>(1);
        ServiceConnection connection =
                new ServiceConnection() {
                    @Override
                    public void onServiceConnected(ComponentName name, IBinder play) {
                        try {
                            send(play, app, what, answeredBy, answer);
                        } catch (Exception e) {
                            android.util.Log.i("ghalbol", "update: " + e);
                            answer.offer(new Bundle());
                        }
                    }

                    @Override
                    public void onServiceDisconnected(ComponentName name) {
                        answer.offer(new Bundle());
                    }
                };
        try {
            Intent service = new Intent(ACTION).setPackage(PLAY);
            if (!app.bindService(service, connection, Context.BIND_AUTO_CREATE)) {
                return null;
            }
            return answer.poll(ANSWER_WITHIN_S, TimeUnit.SECONDS);
        } catch (SecurityException e) {
            return null;
        } finally {
            // Also after a refused bind; Android keeps the connection until then.
            app.unbindService(connection);
        }
    }

    private static void send(
            IBinder play, Context app, int what, final int answeredBy, final BlockingQueue<Bundle> answer)
            throws Exception {
        Binder callback =
                new Binder() {
                    @Override
                    protected boolean onTransact(int code, Parcel data, Parcel reply, int flags)
                            throws RemoteException {
                        if (code != answeredBy) {
                            return super.onTransact(code, data, reply, flags);
                        }
                        data.enforceInterface(CALLBACK);
                        answer.offer(
                                data.readInt() == 0 ? new Bundle() : Bundle.CREATOR.createFromParcel(data));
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
            play.transact(what, question, null, IBinder.FLAG_ONEWAY);
        } finally {
            question.recycle();
        }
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
