package dev.makepad.android;

import android.Manifest;
import android.app.Activity;
import android.app.KeyguardManager;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Person;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.media.AudioAttributes;
import android.media.AudioManager;
import android.media.Ringtone;
import android.media.RingtoneManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.VibrationEffect;
import android.os.Vibrator;
import android.provider.Settings;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.ArrayList;

/**
 * An incoming call on a phone that lies dark or locked, and the ringing of every incoming call.
 *
 * <p>This page shows over the lock screen. It has only the name and the call's buttons: the
 * activity with the chats never shows there. A voice call can be answered and held without
 * unlocking. A video call asks for the phone's own unlock first, because its pictures are drawn by
 * the app; so does "Video call" during a voice call. With the phone unlocked the page makes room for the app's own call screen.
 *
 * <p>For a call to a closed account ({@link GhalbolClosedCall}) the page has two other buttons: one
 * opens the app, one ends the ringing.
 */
public final class GhalbolCallActivity extends Activity {
    private static final String CHANNEL_ID = "ghalbol_calls";
    static final int NOTICE_ID = 71001;
    /** A group of its own: otherwise Android bundles the call with the other GhalBol notices. */
    static final String NOTICE_GROUP = "ghalbol_call";
    static final long[] VIBRATION = {0, 800, 1200};
    private static final int PERMISSION_REQUEST = 7100;
    private static final int NONE = 0;
    private static final int RINGING = 1;
    private static final int CONNECTED = 2;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    // Only touched on the main thread.
    private static Ringtone sRingtone;
    private static Vibrator sVibrator;
    private static boolean sRinging;

    private static native int callState();

    /** 0: direct, 1: through our server, 2: by the hidden route. */
    private static native int callWay();

    private static native boolean answer();

    private static native void hangUp();

    private static native void setSpeaker(boolean on);

    /** 0: off, 1: on, 2: there is nothing to choose. */
    private static native int speakerState();

    private static native void setMuted(boolean muted);

    /** The app turns the camera on as soon as its call screen is there. */
    private static native void wantVideo();

    // ---- Ringing, called from Rust on any thread ----

    /** Ring like a phone call: the person's ringtone, volume, silent mode and do not disturb. */
    public static void startRinging(final Context context) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        ring(context.getApplicationContext());
                    }
                });
    }

    public static void stopRinging() {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        silence();
                    }
                });
    }

    /** The app's own window does not go dark while it shows a video call. */
    public static void keepScreenOn(final Context context, final boolean on) {
        if (!(context instanceof Activity)) {
            return;
        }
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        int flag = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON;
                        if (on) {
                            ((Activity) context).getWindow().addFlags(flag);
                        } else {
                            ((Activity) context).getWindow().clearFlags(flag);
                        }
                    }
                });
    }

    private static void ring(final Context context) {
        if (sRinging) {
            return;
        }
        sRinging = true;
        // A sound that is being tried on the page in Settings.
        GhalbolSounds.stop();
        AudioAttributes use =
                new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                        .build();
        AudioManager audio = (AudioManager) context.getSystemService(Context.AUDIO_SERVICE);
        try {
            Uri uri = GhalbolSounds.chosen(context, true);
            boolean silent = uri == null;
            sRingtone = silent ? null : RingtoneManager.getRingtone(context, uri);
            if (!silent
                    && (sRingtone == null || Settings.System.DEFAULT_RINGTONE_URI.equals(uri))) {
                uri =
                        RingtoneManager.getActualDefaultRingtoneUri(
                                context, RingtoneManager.TYPE_RINGTONE);
                // No sound chosen in the phone's settings: null, and it only vibrates.
                sRingtone = uri == null ? null : RingtoneManager.getRingtone(context, uri);
            }
            if (sRingtone != null) {
                sRingtone.setAudioAttributes(use);
            }
        } catch (RuntimeException e) {
            sRingtone = null;
        }
        if (audio == null || audio.getRingerMode() != AudioManager.RINGER_MODE_SILENT) {
            sVibrator = (Vibrator) context.getSystemService(Context.VIBRATOR_SERVICE);
            if (sVibrator != null && sVibrator.hasVibrator()) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    sVibrator.vibrate(VibrationEffect.createWaveform(VIBRATION, 0), use);
                } else {
                    sVibrator.vibrate(VIBRATION, 0, use);
                }
            }
        }
        keepPlaying();
    }

    /** A ringtone plays once; start it again for as long as it rings. */
    private static void keepPlaying() {
        if (!sRinging || sRingtone == null) {
            return;
        }
        try {
            if (!sRingtone.isPlaying()) {
                sRingtone.play();
            }
        } catch (RuntimeException e) {
            sRingtone = null;
            return;
        }
        MAIN.postDelayed(
                new Runnable() {
                    @Override
                    public void run() {
                        keepPlaying();
                    }
                },
                1000);
    }

    private static void silence() {
        sRinging = false;
        if (sRingtone != null) {
            sRingtone.stop();
            sRingtone = null;
        }
        if (sVibrator != null) {
            sVibrator.cancel();
            sVibrator = null;
        }
    }

    /**
     * Announce a call while the app is not on the screen. A phone in use shows a banner; a dark or
     * locked one opens this page. {@code words}: see {@link #onCreate}.
     */
    public static void postNotice(Context context, String title, String name, String[] words) {
        NotificationManager manager =
                (NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE);
        Intent page = new Intent(context, GhalbolCallActivity.class);
        page.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_NO_USER_ACTION);
        page.putExtra("title", title);
        page.putExtra("name", name);
        page.putExtra("words", words);
        Intent answered = new Intent(page).putExtra("answer", true);
        int flags = PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE;
        Notification.Builder notice;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            notice = new Notification.Builder(context, silentChannel(context, title));
        } else {
            notice = new Notification.Builder(context).setPriority(Notification.PRIORITY_MAX);
        }
        notice.setSmallIcon(android.R.drawable.sym_call_incoming)
                .setContentTitle(title)
                .setContentText(name)
                .setCategory(Notification.CATEGORY_CALL)
                .setGroup(NOTICE_GROUP)
                .setOngoing(true)
                .setContentIntent(
                        PendingIntent.getActivity(context, NOTICE_ID, toApp(context), flags))
                .setFullScreenIntent(
                        PendingIntent.getActivity(context, NOTICE_ID + 1, page, flags), true);
        PendingIntent accept = PendingIntent.getActivity(context, NOTICE_ID + 2, answered, flags);
        PendingIntent decline =
                PendingIntent.getBroadcast(
                        context, NOTICE_ID, new Intent(context, Declined.class), flags);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            // The look of a phone call, above all other notices, with the system's own buttons.
            Person caller = new Person.Builder().setName(name).setImportant(true).build();
            notice.setContentText(title)
                    .setStyle(
                            Notification.CallStyle.forIncomingCall(caller, decline, accept)
                                    .setIsVideo("1".equals(words[7])));
        } else {
            notice.addAction(new Notification.Action.Builder(null, words[1], decline).build())
                    .addAction(new Notification.Action.Builder(null, words[0], accept).build());
        }
        manager.notify(NOTICE_ID, notice.build());
    }

    /** The ringing is ours: a notice would sound only once. */
    static String silentChannel(Context context, String title) {
        NotificationChannel channel =
                new NotificationChannel(CHANNEL_ID, title, NotificationManager.IMPORTANCE_HIGH);
        channel.setSound(null, null);
        channel.enableVibration(false);
        ((NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE))
                .createNotificationChannel(channel);
        return CHANNEL_ID;
    }

    /** "Decline" on the notice. */
    public static final class Declined extends BroadcastReceiver {
        @Override
        public void onReceive(final Context context, Intent intent) {
            stopRinging();
            final PendingResult result = goAsync();
            inBackground(
                    new Runnable() {
                        @Override
                        public void run() {
                            try {
                                hangUp();
                            } catch (UnsatisfiedLinkError e) {
                                // Android has ended the app since, and the call with it.
                                ((NotificationManager)
                                                context.getSystemService(NOTIFICATION_SERVICE))
                                        .cancel(NOTICE_ID);
                            } finally {
                                result.finish();
                            }
                        }
                    });
        }
    }

    static Intent toApp(Context context) {
        return new Intent(context, appActivity(context))
                .addFlags(
                        Intent.FLAG_ACTIVITY_NEW_TASK
                                | Intent.FLAG_ACTIVITY_SINGLE_TOP
                                | Intent.FLAG_ACTIVITY_CLEAR_TOP);
    }

    private static Class<?> appActivity(Context context) {
        Intent launch =
                context.getPackageManager().getLaunchIntentForPackage(context.getPackageName());
        try {
            return Class.forName(launch.getComponent().getClassName());
        } catch (ClassNotFoundException | RuntimeException e) {
            return MakepadActivity.class;
        }
    }

    // ---- What the app may do ----

    /** What {@link #missing} counts. The same bits are in host/identity.rs. */
    private static final int NOTICES = 1;
    private static final int LOCK_SCREEN = 2;
    private static final int MICROPHONE = 4;
    private static final int CAMERA = 8;

    /**
     * Ask for notices, once somebody is signed in. Without them a call cannot show on a locked
     * phone. False when there is nothing to ask; otherwise as {@link #askMedia}.
     */
    public static boolean askNotices(final Activity activity) {
        final String notices = "android.permission.POST_NOTIFICATIONS";
        if (Build.VERSION.SDK_INT < 33 || allowed(activity, notices)) {
            return false;
        }
        activity.runOnUiThread(
                new Runnable() {
                    @Override
                    public void run() {
                        activity.requestPermissions(new String[] {notices}, PERMISSION_REQUEST);
                    }
                });
        return true;
    }

    /**
     * What the person or the phone does not allow, of what this device has. Microphone and camera
     * count only once they were asked for: before that nobody has refused them.
     */
    public static int missing(Context context) {
        NotificationManager manager =
                (NotificationManager) context.getSystemService(NOTIFICATION_SERVICE);
        PackageManager device = context.getPackageManager();
        int missing = manager.areNotificationsEnabled() ? 0 : NOTICES;
        if (!mayCoverLockScreen(manager)) {
            missing |= LOCK_SCREEN;
        }
        if (device.hasSystemFeature(PackageManager.FEATURE_MICROPHONE)
                && !allowed(context, Manifest.permission.RECORD_AUDIO)) {
            missing |= MICROPHONE;
        }
        if (device.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
                && !allowed(context, Manifest.permission.CAMERA)) {
            missing |= CAMERA;
        }
        return missing & (NOTICES | LOCK_SCREEN | asked(context, 0));
    }

    /** Which of microphone and camera were ever asked for, from now on also {@code more}. */
    private static int asked(Context context, int more) {
        SharedPreferences told = context.getSharedPreferences("ghalbol_calls", MODE_PRIVATE);
        int before = told.getInt("media_asked", 0);
        if ((before | more) != before) {
            told.edit().putInt("media_asked", before | more).apply();
        }
        return before | more;
    }

    /** True once for notices and once for the lock screen, when they are missing. */
    public static boolean takeMissingNotice(Context context) {
        SharedPreferences told = context.getSharedPreferences("ghalbol_calls", MODE_PRIVATE);
        int before = told.getInt("missing_told", 0);
        int now = missing(context) & (NOTICES | LOCK_SCREEN) & ~before;
        if (now == 0) {
            return false;
        }
        told.edit().putInt("missing_told", before | now).apply();
        return true;
    }

    /** The phone's page for the first of {@code what}. */
    public static void openMissing(final Activity activity, final int what) {
        final Uri app = Uri.parse("package:" + activity.getPackageName());
        activity.runOnUiThread(
                new Runnable() {
                    @Override
                    public void run() {
                        Intent page = null;
                        if ((what & NOTICES) != 0) {
                            page =
                                    new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                                            .putExtra(
                                                    Settings.EXTRA_APP_PACKAGE,
                                                    activity.getPackageName());
                        } else if ((what & LOCK_SCREEN) != 0) {
                            page =
                                    new Intent(
                                            "android.settings.MANAGE_APP_USE_FULL_SCREEN_INTENT",
                                            app);
                        }
                        try {
                            if (page != null) {
                                activity.startActivity(page);
                                return;
                            }
                        } catch (RuntimeException e) {
                            android.util.Log.w("ghalbol", "permission page: " + e);
                        }
                        openAppSettings(activity);
                    }
                });
    }

    /**
     * Ask for the microphone, the camera or both when they are first used, in one question: Android
     * drops a question that comes while another one is open. False when there is nothing to ask;
     * otherwise the answer comes to {@code onRequestPermissionsResult}, also when Android gives it
     * without showing the question.
     */
    public static boolean askMedia(final Activity activity, boolean microphone, boolean camera) {
        final ArrayList<String> missing = new ArrayList<>();
        if (microphone && !allowed(activity, Manifest.permission.RECORD_AUDIO)) {
            missing.add(Manifest.permission.RECORD_AUDIO);
        }
        if (camera && !allowed(activity, Manifest.permission.CAMERA)) {
            missing.add(Manifest.permission.CAMERA);
        }
        // Also if allowed now: the person can take it back in the phone's settings.
        asked(activity, (microphone ? MICROPHONE : 0) | (camera ? CAMERA : 0));
        if (missing.isEmpty()) {
            return false;
        }
        activity.runOnUiThread(
                new Runnable() {
                    @Override
                    public void run() {
                        activity.requestPermissions(
                                missing.toArray(new String[0]), PERMISSION_REQUEST);
                    }
                });
        return true;
    }

    /** Without the microphone a call is one-sided: the other person hears nothing. */
    public static boolean microphoneRefused(Context context) {
        return !allowed(context, Manifest.permission.RECORD_AUDIO);
    }

    /** After two refusals Android answers without asking; then only its settings help. */
    public static void openAppSettings(final Activity activity) {
        activity.runOnUiThread(
                new Runnable() {
                    @Override
                    public void run() {
                        try {
                            activity.startActivity(
                                    new Intent(
                                            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                            Uri.parse("package:" + activity.getPackageName())));
                        } catch (RuntimeException e) {
                            android.util.Log.w("ghalbol", "app settings: " + e);
                        }
                    }
                });
    }

    private static boolean allowed(Context context, String permission) {
        return context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
    }

    /**
     * Android 14 has a switch of its own for calls over the lock screen. It is on for a new app
     * unless the store turned it off.
     */
    private static boolean mayCoverLockScreen(NotificationManager manager) {
        if (Build.VERSION.SDK_INT < 34) {
            return true;
        }
        try {
            return !Boolean.FALSE.equals(
                    NotificationManager.class.getMethod("canUseFullScreenIntent").invoke(manager));
        } catch (ReflectiveOperationException | RuntimeException e) {
            return true;
        }
    }

    // ---- The page ----

    private TextView mTitle;
    private TextView mName;
    private Button mAccept;
    private Button mDecline;
    private Button mMute;
    private Button mSpeaker;
    private Button mVideo;
    private String[] mWords = {};
    private boolean mMuted;
    private boolean mAnswering;
    /** The account is closed: nothing is known of the call but that there is one. */
    private boolean mClosed;
    /** Not on the screen: the screen is dark, or something else is in front. */
    private boolean mStopped;

    private long mConnectedAt;
    /** "Video call" was tapped, and the phone is being unlocked. */
    private boolean mWantsVideo;
    /** Something is close to the screen, as in a pocket. */
    private boolean mCovered;

    private final SensorEventListener mNear =
            new SensorEventListener() {
                @Override
                public void onSensorChanged(SensorEvent event) {
                    mCovered = event.values[0] < Math.min(5, event.sensor.getMaximumRange());
                }

                @Override
                public void onAccuracyChanged(Sensor sensor, int accuracy) {}
            };

    private final Runnable mLook =
            new Runnable() {
                @Override
                public void run() {
                    look();
                }
            };

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (Build.VERSION.SDK_INT >= 27) {
            setShowWhenLocked(true);
            setTurnScreenOn(true);
        }
        getWindow()
                .addFlags(
                        WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED
                                | WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON
                                | WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setVolumeControlStream(AudioManager.STREAM_RING);

        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setGravity(Gravity.CENTER_HORIZONTAL);
        page.setPadding(dp(24), dp(72), dp(24), dp(48));
        mTitle = label(18, 0xFFC5D0DE);
        mName = label(32, Color.WHITE);
        page.addView(mTitle, wide());
        page.addView(mName, wide());
        page.addView(new View(this), new LinearLayout.LayoutParams(0, 0, 1));

        LinearLayout tools = row();
        mMute = button(0xFF2A3A52);
        mSpeaker = button(0xFF2A3A52);
        tools.addView(mMute, half());
        tools.addView(mSpeaker, half());
        page.addView(tools, wide());
        LinearLayout calls = row();
        mDecline = button(0xFFC62828);
        mAccept = button(0xFF1B8F4D);
        mVideo = button(0xFF2A3A52);
        calls.addView(mDecline, half());
        calls.addView(mAccept, half());
        // Where Accept was: End call must not be under a finger that taps twice.
        calls.addView(mVideo, half());
        page.addView(calls, wide());
        // A button that follows the finger leaves its row.
        calls.setClipChildren(false);
        calls.setClipToPadding(false);
        page.setClipChildren(false);
        page.setClipToPadding(false);
        mAccept.setOnTouchListener(new Swipe());
        mDecline.setOnTouchListener(new Swipe());
        // The room for the system bars takes the place of a view's own margins, so they need two.
        FrameLayout screen = new FrameLayout(this);
        screen.setBackgroundColor(0xFF0B1220);
        screen.setFitsSystemWindows(true);
        screen.addView(page);
        setContentView(screen);

        mAccept.setOnClickListener(
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        if (mClosed) {
                            unlockThenOpenApp();
                        } else {
                            accept();
                        }
                    }
                });
        mDecline.setOnClickListener(
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        if (mClosed) {
                            GhalbolClosedCall.decline(GhalbolCallActivity.this);
                            finishAndRemoveTask();
                            return;
                        }
                        stopRinging();
                        inBackground(
                                new Runnable() {
                                    @Override
                                    public void run() {
                                        hangUp();
                                    }
                                });
                        finishAndRemoveTask();
                    }
                });
        mMute.setOnClickListener(
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        if (microphoneRefused(GhalbolCallActivity.this)) {
                            // Android asks only on an unlocked phone; the app's call screen, which
                            // comes next, says the same and asks.
                            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                                ((KeyguardManager) getSystemService(KEYGUARD_SERVICE))
                                        .requestDismissKeyguard(GhalbolCallActivity.this, null);
                            }
                            return;
                        }
                        mMuted = !mMuted;
                        final boolean muted = mMuted;
                        inBackground(
                                new Runnable() {
                                    @Override
                                    public void run() {
                                        setMuted(muted);
                                    }
                                });
                        paint(CONNECTED);
                    }
                });
        mSpeaker.setOnClickListener(
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        setSpeaker(speakerState() == 0);
                        paint(CONNECTED);
                    }
                });
        mVideo.setOnClickListener(
                new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        unlockForVideo();
                    }
                });
        read(getIntent());
        // Made anew by Android, the page has answered already.
        if (state == null) {
            answerIfAsked(getIntent());
        }
    }

    /** "Accept" on the notice. */
    private void answerIfAsked(Intent intent) {
        if (!isFinishing() && !mClosed && intent.getBooleanExtra("answer", false)) {
            accept();
        }
    }

    /** Another call while this page is still up. */
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        read(intent);
        answerIfAsked(intent);
    }

    /** {@code words}: accept, decline, end, mute, unmute, speaker, speaker off, "1" for video, not heard, video call, and the three ways of {@code callWay}. */
    private void read(Intent intent) {
        String[] words = intent.getStringArrayExtra("words");
        String[] closed = intent.getStringArrayExtra("closed");
        mClosed = closed != null;
        if (mClosed) {
            words = new String[] {closed[0], closed[1], "", "", "", "", "", "", "", ""};
        }
        if (words == null || words.length < 10) {
            finishAndRemoveTask();
            return;
        }
        mWords = words;
        mMuted = false;
        mAnswering = false;
        mWantsVideo = false;
        mConnectedAt = 0;
        // The last call let the screen go dark.
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setVolumeControlStream(AudioManager.STREAM_RING);
        mTitle.setText(intent.getStringExtra("title"));
        mName.setText(intent.getStringExtra("name"));
        paint(RINGING);
    }

    @Override
    protected void onStart() {
        super.onStart();
        mStopped = false;
        mCovered = false;
        SensorManager sensors = (SensorManager) getSystemService(SENSOR_SERVICE);
        Sensor near = sensors == null ? null : sensors.getDefaultSensor(Sensor.TYPE_PROXIMITY);
        if (near != null) {
            sensors.registerListener(mNear, near, SensorManager.SENSOR_DELAY_NORMAL);
        }
        MAIN.removeCallbacks(mLook);
        look();
    }

    /**
     * It goes on following the call. A page left from a call that ended while the screen was dark
     * was used again for the next one, and Android 8 does not light the screen for a used page.
     */
    @Override
    protected void onStop() {
        super.onStop();
        mStopped = true;
        SensorManager sensors = (SensorManager) getSystemService(SENSOR_SERVICE);
        if (sensors != null) {
            sensors.unregisterListener(mNear);
        }
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        MAIN.removeCallbacks(mLook);
    }

    /** Follow the call: it may be answered, ended or missed without this page. */
    private void look() {
        if (mClosed) {
            if (GhalbolClosedCall.left(this) <= 0) {
                finishAndRemoveTask();
            } else {
                MAIN.postDelayed(mLook, 500);
            }
            return;
        }
        int state;
        try {
            state = callState();
        } catch (UnsatisfiedLinkError e) {
            // The app's process has restarted: there is no call any more.
            state = NONE;
        }
        if (state == NONE && !mAnswering) {
            finishAndRemoveTask();
            return;
        }
        if (state == CONNECTED && !mStopped) {
            mAnswering = false;
            if (!locked()) {
                openApp();
                return;
            }
            if (mConnectedAt == 0) {
                mConnectedAt = android.os.SystemClock.elapsedRealtime();
                setVolumeControlStream(AudioManager.STREAM_VOICE_CALL);
                getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
            paint(CONNECTED);
        }
        MAIN.postDelayed(mLook, 500);
    }

    private void paint(int state) {
        boolean connected = state == CONNECTED;
        // Headsets come and go, and a call can become a video call.
        int speaker = connected ? speakerState() : 0;
        mAccept.setText(mWords[0]);
        mAccept.setVisibility(connected ? View.GONE : View.VISIBLE);
        mAccept.setEnabled(!mAnswering);
        mDecline.setText(connected ? mWords[2] : mWords[1]);
        mMute.setText(
                microphoneRefused(this) ? mWords[8] : mMuted ? mWords[4] : mWords[3]);
        mSpeaker.setText(speaker == 1 ? mWords[5] : mWords[6]);
        mMute.setVisibility(connected ? View.VISIBLE : View.GONE);
        mSpeaker.setVisibility(connected && speaker != 2 ? View.VISIBLE : View.GONE);
        mVideo.setText(mWords[9]);
        mVideo.setVisibility(connected ? View.VISIBLE : View.GONE);
        // The second of two quick taps on Accept is not meant for it.
        mVideo.setEnabled(
                mConnectedAt > 0
                        && android.os.SystemClock.elapsedRealtime() - mConnectedAt >= 1000);
        if (connected && mConnectedAt > 0) {
            long s = (android.os.SystemClock.elapsedRealtime() - mConnectedAt) / 1000;
            String time = android.text.format.DateUtils.formatElapsedTime(s);
            int way = 10 + callWay();
            mTitle.setText(way < mWords.length ? mWords[way] + " · " + time : time);
        }
    }

    private void accept() {
        stopRinging();
        if (!locked()) {
            askThenAnswer();
            return;
        }
        // Android shows its questions only on an unlocked phone.
        boolean unlockFirst = video() || !allowed(this, Manifest.permission.RECORD_AUDIO);
        if (!unlockFirst || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            answerNow(false);
            return;
        }
        KeyguardManager keyguard = (KeyguardManager) getSystemService(KEYGUARD_SERVICE);
        keyguard.requestDismissKeyguard(
                this,
                new KeyguardManager.KeyguardDismissCallback() {
                    @Override
                    public void onDismissSucceeded() {
                        askThenAnswer();
                    }
                });
    }

    /** The person types the password there, and then the call arrives. */
    private void unlockThenOpenApp() {
        GhalbolClosedCall.seen(this);
        MAIN.removeCallbacks(mLook);
        if (!locked()) {
            openApp();
            return;
        }
        ((KeyguardManager) getSystemService(KEYGUARD_SERVICE))
                .requestDismissKeyguard(
                        this,
                        new KeyguardManager.KeyguardDismissCallback() {
                            @Override
                            public void onDismissSucceeded() {
                                openApp();
                            }

                            @Override
                            public void onDismissCancelled() {
                                finishAndRemoveTask();
                            }

                            @Override
                            public void onDismissError() {
                                openApp();
                            }
                        });
    }

    /**
     * The app draws the pictures, and it has the chats: it never shows on a locked phone. Once the
     * phone is unlocked, {@link #openApp} hands the wish over.
     */
    private void unlockForVideo() {
        mWantsVideo = true;
        if (!locked() || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            openApp();
            return;
        }
        ((KeyguardManager) getSystemService(KEYGUARD_SERVICE))
                .requestDismissKeyguard(
                        this,
                        new KeyguardManager.KeyguardDismissCallback() {
                            @Override
                            public void onDismissSucceeded() {
                                openApp();
                            }

                            @Override
                            public void onDismissCancelled() {
                                mWantsVideo = false;
                            }

                            @Override
                            public void onDismissError() {
                                mWantsVideo = false;
                            }
                        });
    }

    private boolean video() {
        return "1".equals(mWords[7]);
    }

    private void askThenAnswer() {
        if (!askMedia(this, true, video())) {
            answerNow(true);
        }
    }

    /** The call is answered whatever was allowed: hearing the other person needs no permission. */
    @Override
    public void onRequestPermissionsResult(int request, String[] names, int[] results) {
        super.onRequestPermissionsResult(request, names, results);
        if (request == PERMISSION_REQUEST) {
            answerNow(true);
        }
    }

    private void answerNow(final boolean openApp) {
        mAnswering = true;
        paint(RINGING);
        inBackground(
                new Runnable() {
                    @Override
                    public void run() {
                        final boolean ok = answer();
                        MAIN.post(
                                new Runnable() {
                                    @Override
                                    public void run() {
                                        mAnswering = false;
                                        if (ok && openApp) {
                                            openApp();
                                        } else if (!ok) {
                                            finishAndRemoveTask();
                                        }
                                    }
                                });
                    }
                });
    }

    // `finishAndRemoveTask` everywhere: a plain `finish` leaves an empty second GhalBol among the
    // recent apps.
    private void openApp() {
        // Once: a second time would wipe away the question that Android asks over the app.
        if (isFinishing()) {
            return;
        }
        if (mWantsVideo) {
            mWantsVideo = false;
            wantVideo();
        }
        Intent app = new Intent(this, appActivity(this));
        app.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP);
        startActivity(app);
        finishAndRemoveTask();
    }

    private boolean locked() {
        KeyguardManager keyguard = (KeyguardManager) getSystemService(KEYGUARD_SERVICE);
        return keyguard != null && keyguard.isKeyguardLocked();
    }

    /** A volume key silences the ringing, as for any call. */
    @Override
    public boolean onKeyDown(int code, KeyEvent event) {
        boolean volume = code == KeyEvent.KEYCODE_VOLUME_DOWN || code == KeyEvent.KEYCODE_VOLUME_UP;
        if (volume && mClosed) {
            GhalbolClosedCall.hush(this);
            return true;
        }
        if (volume && sRinging) {
            silence();
            return true;
        }
        return super.onKeyDown(code, event);
    }

    /** A tap is the button's own; from a swipe on, the button follows the finger. */
    private final class Swipe implements View.OnTouchListener {
        private final GhalbolCallSwipe mSwipe = new GhalbolCallSwipe();
        private boolean mFollows;

        @Override
        public boolean onTouch(View button, MotionEvent event) {
            float dp = getResources().getDisplayMetrics().density;
            float x = event.getRawX() / dp;
            float y = event.getRawY() / dp;
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    mFollows = false;
                    // "End call" takes the place of Decline, and is only tapped.
                    if (mConnectedAt > 0) {
                        return false;
                    }
                    mSwipe.down(x, y, event.getEventTime());
                    if (mCovered) {
                        mSwipe.spoil();
                    }
                    return false;
                case MotionEvent.ACTION_POINTER_DOWN:
                    mSwipe.spoil();
                    return mFollows;
                case MotionEvent.ACTION_MOVE:
                    if (mConnectedAt > 0) {
                        return mFollows;
                    }
                    if (mSwipe.move(x, y) && !mFollows) {
                        mFollows = true;
                        MotionEvent end = MotionEvent.obtain(event);
                        end.setAction(MotionEvent.ACTION_CANCEL);
                        button.onTouchEvent(end);
                        end.recycle();
                    }
                    if (mFollows) {
                        button.setTranslationX(mSwipe.dx * dp);
                        button.setTranslationY(mSwipe.dy * dp);
                    }
                    return mFollows;
                case MotionEvent.ACTION_UP:
                    if (!mFollows) {
                        return false;
                    }
                    // Where the finger is, seen from where the button stands without it.
                    float left = event.getX() + button.getTranslationX();
                    float top = event.getY() + button.getTranslationY();
                    boolean on =
                            left >= 0
                                    && top >= 0
                                    && left < button.getWidth()
                                    && top < button.getHeight();
                    letGo(button);
                    if (mSwipe.up(on, event.getEventTime()) != GhalbolCallSwipe.NOTHING
                            && button.isEnabled()) {
                        button.performClick();
                    }
                    return true;
                case MotionEvent.ACTION_CANCEL:
                    letGo(button);
                    return false;
                default:
                    return mFollows;
            }
        }

        private void letGo(View button) {
            mFollows = false;
            button.setTranslationX(0);
            button.setTranslationY(0);
        }
    }

    /** Back must not hang up or leave a ringing call behind. */
    @Override
    public void onBackPressed() {}

    private static void inBackground(Runnable work) {
        new Thread(work, "ghalbol-call-page").start();
    }

    private int dp(int value) {
        return Math.round(
                TypedValue.applyDimension(
                        TypedValue.COMPLEX_UNIT_DIP, value, getResources().getDisplayMetrics()));
    }

    private TextView label(int size, int color) {
        TextView text = new TextView(this);
        text.setTextSize(size);
        text.setTextColor(color);
        text.setGravity(Gravity.CENTER);
        text.setMaxLines(2);
        text.setPadding(0, dp(6), 0, dp(6));
        return text;
    }

    private Button button(int color) {
        Button button = new Button(this);
        GradientDrawable face = new GradientDrawable();
        face.setColor(color);
        face.setCornerRadius(dp(32));
        button.setBackground(face);
        button.setTextColor(Color.WHITE);
        button.setTextSize(18);
        button.setAllCaps(false);
        button.setMinHeight(dp(64));
        return button;
    }

    private LinearLayout row() {
        LinearLayout row = new LinearLayout(this);
        row.setPadding(0, dp(8), 0, dp(8));
        // Next to a button with two lines of words the other one stood lower, and was cut off.
        row.setBaselineAligned(false);
        return row;
    }

    private static ViewGroup.LayoutParams wide() {
        return new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
    }

    private LinearLayout.LayoutParams half() {
        LinearLayout.LayoutParams half =
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1);
        half.setMargins(dp(8), 0, dp(8), 0);
        return half;
    }
}
