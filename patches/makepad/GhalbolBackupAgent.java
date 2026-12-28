package dev.makepad.android;

import android.app.backup.BackupAgent;
import android.app.backup.BackupDataInput;
import android.app.backup.BackupDataOutput;
import android.app.backup.BackupManager;
import android.app.backup.FullBackupDataOutput;
import android.os.Build;
import android.os.ParcelFileDescriptor;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;

/**
 * Hands the encrypted copy of the account to Android's backup, and takes it back when the app is
 * installed again. It opens nothing: {@code account_copy.rs} writes and reads the files, see
 * docs/ACCOUNT_COPY.md.
 *
 * <p>This is a key/value backup on purpose. The other kind (Auto Backup) closes the app to read its
 * files, and GhalBol would then miss messages and calls until somebody opens and unlocks it.
 *
 * <p>Files in {@code copy/} of the app's data folder: {@code account} and {@code messages} go out,
 * {@code found-account} and {@code found-messages} came back, {@code status} says how the last
 * backup went, {@code unwanted} is there while the person wants no copy.
 */
public final class GhalbolBackupAgent extends BackupAgent {
    private static final String[] PARTS = {"account", "messages"};
    /** Read from the backup into memory, so a damaged size must not ask for all of it. */
    private static final int MAX_PART_BYTES = 8 * 1024 * 1024;
    /** What Android remembers of a backup that deleted everything, once it has arrived. */
    private static final int DELETED = 1;

    @Override
    public void onBackup(
            ParcelFileDescriptor oldState, BackupDataOutput data, ParcelFileDescriptor newState)
            throws IOException {
        byte[][] parts = new byte[PARTS.length][];
        long total = 0;
        for (int i = 0; i < PARTS.length; i++) {
            parts[i] = read(new File(folder(), PARTS[i]));
            total += parts[i] == null ? 0 : parts[i].length;
        }
        boolean wanted = parts[0] != null;
        if (!wanted && !new File(folder(), "unwanted").isFile()) {
            // No account is open on this phone yet, perhaps because the copy that came back still
            // waits for its password. Writing nothing keeps what the backup holds.
            return;
        }
        if (!wanted && deletedBefore(oldState)) {
            remember(newState);
            status("deleted");
            return;
        }
        if (wanted && !encryptedOnTheWay(data)) {
            // Nothing goes out, and what an earlier backup holds stays there.
            status("no_lock");
            return;
        }
        if (total > data.getQuota()) {
            // The account goes before the messages.
            parts[1] = null;
        }
        for (int i = 0; i < PARTS.length; i++) {
            if (parts[i] == null) {
                // Deletes the part that an earlier backup holds.
                data.writeEntityHeader(PARTS[i], -1);
            } else {
                data.writeEntityHeader(PARTS[i], parts[i].length);
                data.writeEntityData(parts[i], parts[i].length);
            }
        }
        if (wanted) {
            status("ok");
        } else {
            remember(newState);
            // Android gives the state back only after a backup that arrived, so ask for one more.
            new BackupManager(this).dataChanged();
        }
    }

    private static boolean deletedBefore(ParcelFileDescriptor oldState) throws IOException {
        if (oldState == null) {
            return false;
        }
        // Not closed: the file belongs to Android.
        return new FileInputStream(oldState.getFileDescriptor()).read() == DELETED;
    }

    private static void remember(ParcelFileDescriptor newState) throws IOException {
        new FileOutputStream(newState.getFileDescriptor()).write(DELETED);
    }

    @Override
    public void onRestore(BackupDataInput data, int appVersionCode, ParcelFileDescriptor newState)
            throws IOException {
        while (data.readNextHeader()) {
            String key = data.getKey();
            int size = data.getDataSize();
            if (!isPart(key) || size <= 0 || size > MAX_PART_BYTES) {
                data.skipEntityData();
                continue;
            }
            byte[] part = new byte[size];
            int read = 0;
            while (read < size) {
                int n = data.readEntityData(part, read, size - read);
                if (n <= 0) {
                    break;
                }
                read += n;
            }
            if (read == size) {
                write(new File(folder(), "found-" + key), part);
            }
        }
    }

    /** No plain copy of the app's files, whoever asks for one. */
    @Override
    public void onFullBackup(FullBackupDataOutput data) {}

    @Override
    public void onQuotaExceeded(long backupDataBytes, long quotaBytes) {
        try {
            status("too_big");
        } catch (IOException ignored) {
            // Only the line in Settings is missing then.
        }
    }

    /**
     * Android encrypts the backup with the screen lock from version 9 on; copying straight to a new
     * phone never passes Google.
     */
    private static boolean encryptedOnTheWay(BackupDataOutput data) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return false;
        }
        int safe = FLAG_CLIENT_SIDE_ENCRYPTION_ENABLED | FLAG_DEVICE_TO_DEVICE_TRANSFER;
        return (data.getTransportFlags() & safe) != 0;
    }

    private static boolean isPart(String key) {
        for (String part : PARTS) {
            if (part.equals(key)) {
                return true;
            }
        }
        return false;
    }

    /** {@code copy/} in the folder that {@code storage_v1.rs} uses for this package. */
    private File folder() {
        File files = getFilesDir();
        String app = getPackageName();
        return new File("com.ghalbol".equals(app) ? files : new File(files, app), "copy");
    }

    private void status(String what) throws IOException {
        String line = System.currentTimeMillis() + " " + what;
        write(new File(folder(), "status"), line.getBytes(StandardCharsets.UTF_8));
    }

    private static byte[] read(File file) throws IOException {
        return file.isFile() ? Files.readAllBytes(file.toPath()) : null;
    }

    private static void write(File file, byte[] bytes) throws IOException {
        File folder = file.getParentFile();
        if (!folder.isDirectory() && !folder.mkdirs()) {
            throw new IOException("no folder for the copy");
        }
        File half = new File(folder, file.getName() + ".new");
        try (FileOutputStream out = new FileOutputStream(half)) {
            out.write(bytes);
            out.getFD().sync();
        }
        if (!half.renameTo(file)) {
            throw new IOException("copy not kept");
        }
    }
}
