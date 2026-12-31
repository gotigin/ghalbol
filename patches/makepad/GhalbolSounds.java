package dev.makepad.android;

import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.database.Cursor;
import android.media.AudioAttributes;
import android.media.MediaPlayer;
import android.media.Ringtone;
import android.media.RingtoneManager;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.provider.Settings;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * The sounds that the person chose for calls and for messages. {@code sounds.rs} shows the choice.
 *
 * <p>A sound is known by "app" (GhalBol's own), "device" (what the phone uses), "none", or its address.
 * Android never changes the sound of a channel, so another sound means another channel.
 */
public final class GhalbolSounds {
    private static final String APP = "app";
    private static final String DEVICE = "device";
    private static final String NONE = "none";
    /** Before the address of a document that the person picked. */
    private static final String PICKED = "picked:";
    /** Longer than any song; a film picked by mistake must not fill the phone. */
    private static final long MOST_BYTES = 30L * 1024 * 1024;

    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static Ringtone sTried;

    private GhalbolSounds() {}

    private static SharedPreferences prefs(Context context) {
        return context.getSharedPreferences("ghalbol_sounds", Context.MODE_PRIVATE);
    }

    private static String key(boolean call) {
        return call ? "call" : "message";
    }

    // ---- What is chosen ----

    /** Null: silence. */
    static Uri chosen(Context context, boolean call) {
        String id = prefs(context).getString(key(call), call ? DEVICE : APP);
        String copy = prefs(context).getString(key(call) + "_copy", null);
        return copy != null ? copyUri(context, copy) : uri(context, call, id);
    }

    private static Uri uri(Context context, boolean call, String id) {
        switch (id) {
            case NONE:
                return null;
            case DEVICE:
                // These stand for whatever is chosen in the phone's settings, now or later.
                return call
                        ? Settings.System.DEFAULT_RINGTONE_URI
                        : Settings.System.DEFAULT_NOTIFICATION_URI;
            case APP:
                return Uri.parse(
                        "android.resource://"
                                + context.getPackageName()
                                + (call ? "/raw/ghalbol_ring" : "/raw/ghalbol_message"));
            default:
                return Uri.parse(id);
        }
    }

    /** The id, a tab, and the name if it is not one of the three. Called from Rust. */
    public static String current(Context context, boolean call) {
        SharedPreferences prefs = prefs(context);
        String id = prefs.getString(key(call), call ? DEVICE : APP);
        String name = prefs.getString(key(call) + "_name", "");
        if (!call) {
            // The person may have changed it in the phone's settings.
            Uri real = messageChannel(context).getSound();
            Uri known = chosen(context, false);
            if (real == null) {
                return NONE + "\t";
            }
            if (!real.equals(known)) {
                if (real.equals(Settings.System.DEFAULT_NOTIFICATION_URI)) {
                    return DEVICE + "\t";
                }
                return real + "\t" + title(context, real);
            }
        }
        return id + "\t" + name;
    }

    /** The phone's own sounds, one in a line: address, tab, name. Called from Rust. */
    public static String list(Context context, boolean call) {
        StringBuilder all = new StringBuilder();
        try {
            RingtoneManager manager = new RingtoneManager(context);
            manager.setType(
                    call ? RingtoneManager.TYPE_RINGTONE : RingtoneManager.TYPE_NOTIFICATION);
            Cursor cursor = manager.getCursor();
            for (int i = 0; cursor != null && i < cursor.getCount(); i++) {
                Uri uri = manager.getRingtoneUri(i);
                if (uri != null && cursor.moveToPosition(i)) {
                    String name = cursor.getString(RingtoneManager.TITLE_COLUMN_INDEX);
                    all.append(uri).append('\t').append(line(name)).append('\n');
                }
            }
        } catch (RuntimeException e) {
            // Some makers changed this list. The other choices are still there.
        }
        return all.toString();
    }

    private static String line(String name) {
        return name == null ? "" : name.replaceAll("\\s+", " ").trim();
    }

    private static String title(Context context, Uri uri) {
        try {
            Ringtone sound = RingtoneManager.getRingtone(context, uri);
            return sound == null ? "" : line(sound.getTitle(context));
        } catch (RuntimeException e) {
            return "";
        }
    }

    // ---- Choosing ----

    /** False: it can't be played, and nothing has changed. Called from Rust, not on the main thread. */
    public static synchronized boolean choose(
            Context context, boolean call, String id, String name) {
        String copy = null;
        if (id.startsWith(PICKED)) {
            Uri picked = Uri.parse(id.substring(PICKED.length()));
            name = nameOf(context, picked);
            copy = copy(context, call, picked);
            if (copy == null) {
                return false;
            }
        } else if (id.startsWith("content://") && !id.startsWith("content://media/internal/")) {
            // Added by the person. A copy also plays where only this app may read the sound.
            copy = copy(context, call, Uri.parse(id));
            if (copy == null) {
                return false;
            }
        }
        SharedPreferences prefs = prefs(context);
        String before = prefs.getString(key(call) + "_copy", null);
        NotificationChannel old = call ? null : messageChannel(context);
        prefs.edit()
                .putString(key(call), id)
                .putString(key(call) + "_name", line(name))
                .putString(key(call) + "_copy", copy)
                .putInt(key(call) + "_channel", prefs.getInt(key(call) + "_channel", 0) + 1)
                .commit();
        if (call) {
            GhalbolClosedCall.forgetChannels(context);
        } else {
            GhalbolChatNotices.replace(context, old, chosen(context, false));
        }
        if (before != null) {
            new File(folder(context), before).delete();
        }
        return true;
    }

    /** {@code base} until a sound was chosen, then another name for each. */
    static String channelId(Context context, boolean call, String base) {
        int n = prefs(context).getInt(key(call) + "_channel", 0);
        return n == 0 ? base : base + "_" + n;
    }

    private static NotificationChannel messageChannel(Context context) {
        String id = GhalbolChatNotices.channel(context);
        return ((NotificationManager) context.getSystemService(Context.NOTIFICATION_SERVICE))
                .getNotificationChannel(id);
    }

    private static String nameOf(Context context, Uri document) {
        String[] column = {OpenableColumns.DISPLAY_NAME};
        try (Cursor found =
                context.getContentResolver().query(document, column, null, null, null)) {
            if (found != null && found.moveToFirst() && found.getString(0) != null) {
                return found.getString(0).replaceFirst("\\.[A-Za-z0-9]{1,5}$", "");
            }
        } catch (RuntimeException e) {
            // Without a name, then.
        }
        return "";
    }

    // ---- Copies ----

    private static File folder(Context context) {
        return new File(context.getFilesDir(), "sounds");
    }

    /** The name of the copy, or null if it can't be read or is no sound. */
    private static String copy(Context context, boolean call, Uri from) {
        File folder = folder(context);
        folder.mkdirs();
        String name = key(call) + "-" + java.util.UUID.randomUUID();
        File file = new File(folder, name);
        long left = MOST_BYTES;
        try (InputStream in = context.getContentResolver().openInputStream(from);
                OutputStream out = new FileOutputStream(file)) {
            byte[] part = new byte[64 * 1024];
            for (int n; in != null && left >= 0 && (n = in.read(part)) > 0; left -= n) {
                out.write(part, 0, n);
            }
        } catch (IOException | RuntimeException e) {
            left = -1;
        }
        if (left >= 0 && plays(file)) {
            return name;
        }
        file.delete();
        return null;
    }

    private static boolean plays(File file) {
        MediaPlayer player = new MediaPlayer();
        try {
            player.setDataSource(file.getPath());
            player.prepare();
            for (MediaPlayer.TrackInfo track : player.getTrackInfo()) {
                if (track.getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO) {
                    return true;
                }
            }
            return false;
        } catch (IOException | RuntimeException e) {
            return false;
        } finally {
            player.release();
        }
    }

    private static Uri copyUri(Context context, String name) {
        Uri uri =
                new Uri.Builder()
                        .scheme("content")
                        .authority(context.getPackageName() + ".sounds")
                        .appendPath(name)
                        .build();
        // The part of Android that plays the sounds of notices. Its permission ends with a restart of
        // the phone, so it gets it again before every notice.
        try {
            context.grantUriPermission(
                    "com.android.systemui", uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
        } catch (RuntimeException e) {
            // A phone without that part.
        }
        return uri;
    }

    /** Lets Android read the copies, and nobody else. */
    public static final class Provider extends ContentProvider {
        @Override
        public boolean onCreate() {
            return true;
        }

        @Override
        public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
            String name = uri.getLastPathSegment();
            if (name == null || !name.matches("(call|message)-[0-9a-f-]+") || !"r".equals(mode)) {
                throw new FileNotFoundException();
            }
            return ParcelFileDescriptor.open(
                    new File(folder(getContext()), name), ParcelFileDescriptor.MODE_READ_ONLY);
        }

        @Override
        public String getType(Uri uri) {
            return "audio/*";
        }

        @Override
        public Cursor query(Uri uri, String[] columns, String where, String[] args, String order) {
            return null;
        }

        @Override
        public Uri insert(Uri uri, ContentValues values) {
            return null;
        }

        @Override
        public int update(Uri uri, ContentValues values, String where, String[] args) {
            return 0;
        }

        @Override
        public int delete(Uri uri, String where, String[] args) {
            return 0;
        }
    }

    // ---- Listening before choosing ----

    /** Plays {@code id} once, as loud as it will be. Called from Rust. */
    public static void play(final Context context, final boolean call, final String id) {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        stop();
                        Uri uri =
                                id.equals(prefs(context).getString(key(call), null))
                                        ? chosen(context, call)
                                        : uri(context, call, id);
                        if (uri == null) {
                            return;
                        }
                        try {
                            sTried = RingtoneManager.getRingtone(context, uri);
                            if (sTried != null) {
                                sTried.setAudioAttributes(use(call));
                                sTried.play();
                            }
                        } catch (RuntimeException e) {
                            sTried = null;
                        }
                    }
                });
    }

    /** Called from Rust. */
    public static void stopPlaying() {
        MAIN.post(
                new Runnable() {
                    @Override
                    public void run() {
                        stop();
                    }
                });
    }

    /** On the main thread. */
    static void stop() {
        if (sTried != null) {
            sTried.stop();
            sTried = null;
        }
    }

    static AudioAttributes use(boolean call) {
        return new AudioAttributes.Builder()
                .setUsage(
                        call
                                ? AudioAttributes.USAGE_NOTIFICATION_RINGTONE
                                : AudioAttributes.USAGE_NOTIFICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                .build();
    }
}
