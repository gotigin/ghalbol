package dev.makepad.android;

import android.app.Activity;
import android.app.KeyguardManager;
import android.content.Context;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.hardware.fingerprint.FingerprintManager;
import android.os.Build;
import android.os.CancellationSignal;

import java.nio.ByteBuffer;
import java.security.KeyStore;
import java.security.UnrecoverableKeyException;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyPermanentlyInvalidatedException;
import android.util.Log;
import android.security.keystore.KeyProperties;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * BiometricPrompt + Android Keystore AES/GCM for Ghalbol app-password wrapping.
 */
public final class GhalbolBiometricHelper {
    private GhalbolBiometricHelper() {}

    private static final long AUTH_TIMEOUT_MS = 120_000;
    private static final String PROVIDER = "AndroidKeyStore";
    private static final String TRANSFORMATION = "AES/GCM/NoPadding";

    /** Why the last question gave no answer: empty when the person closed it, {@link #KEY_GONE},
     *  {@link #ERROR} and the details, or what the phone says, in its own language. */
    private static volatile String problem = "";

    /** The fingerprints of the phone changed, so the key opens nothing any more. */
    private static final String KEY_GONE = "key gone";

    /** Before an error that is not for the person's eyes. */
    private static final String ERROR = "error: ";

    /** The finger was right, but Android had given up the key meanwhile, for example while it asked
     *  for the PIN after too many wrong fingers. Asked anew, it works. */
    private static final String ASK_AGAIN = "ask again";

    /** The question that is on the screen. */
    private static volatile CancellationSignal asking;

    public static String lastProblem() {
        return problem;
    }

    /** Close the phone's question, if it is open: something more urgent needs the screen. */
    public static void stopAsking() {
        CancellationSignal open = asking;
        if (open != null) {
            open.cancel();
        }
    }

    private static String keyAlias(String namespace) {
        return "ghalbol.biometric.v1." + namespace;
    }

    public static boolean isBiometricAvailable(Context context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return false;
        }
        // Keystore keys that need user auth can only be released through a CryptoObject,
        // and only Class 3 (BIOMETRIC_STRONG) sensors may authorize one. A weak-only
        // device (many face unlocks) cannot use this feature, so do not offer it.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            BiometricManager bm = context.getSystemService(BiometricManager.class);
            if (bm == null) {
                return false;
            }
            int code = bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG);
            return code == BiometricManager.BIOMETRIC_SUCCESS;
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            BiometricManager bm = context.getSystemService(BiometricManager.class);
            return bm != null && bm.canAuthenticate() == BiometricManager.BIOMETRIC_SUCCESS;
        }
        // Android 9 has no BiometricManager; its BiometricPrompt knows only fingerprints.
        KeyguardManager km = (KeyguardManager) context.getSystemService(Context.KEYGUARD_SERVICE);
        FingerprintManager fm = context.getSystemService(FingerprintManager.class);
        return km != null
                && km.isDeviceSecure()
                && fm != null
                && fm.isHardwareDetected()
                && fm.hasEnrolledFingerprints();
    }

    public static boolean hasKey(Context context, String namespace) {
        try {
            KeyStore ks = KeyStore.getInstance(PROVIDER);
            ks.load(null);
            return ks.containsAlias(keyAlias(namespace));
        } catch (Exception e) {
            return false;
        }
    }

    public static void deleteKey(Context context, String namespace) {
        try {
            KeyStore ks = KeyStore.getInstance(PROVIDER);
            ks.load(null);
            ks.deleteEntry(keyAlias(namespace));
        } catch (Exception ignored) {
        }
    }

    /** {@code [iv_len (1)][iv][ciphertext]} or null on failure/cancel. */
    public static byte[] enableWrap(Activity activity, String namespace, byte[] password) {
        byte[] wrapped = enableWrapOnce(activity, namespace, password);
        if (wrapped == null && ASK_AGAIN.equals(problem)) {
            wrapped = enableWrapOnce(activity, namespace, password);
        }
        return wrapped;
    }

    private static byte[] enableWrapOnce(Activity activity, String namespace, byte[] password) {
        if (password == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return null;
        }
        problem = "";
        deleteKey(activity, namespace);
        try {
            generateKey(namespace);
        } catch (Exception e) {
            problem = ERROR + e;
            return null;
        }
        try {
            Cipher cipher = Cipher.getInstance(TRANSFORMATION);
            SecretKey key = loadKey(namespace);
            cipher.init(Cipher.ENCRYPT_MODE, key);
            final byte[] iv = cipher.getIV();
            final byte[] pwd = password;
            AtomicReference<byte[]> out = new AtomicReference<>();
            AtomicReference<String> err = new AtomicReference<>();
            CountDownLatch latch = new CountDownLatch(1);
            activity.runOnUiThread(
                    () ->
                            prompt(
                                    activity,
                                    cipher,
                                    latch,
                                    err,
                                    "unlock_with_biometrics",
                                    c -> {
                                        byte[] ct = c.doFinal(pwd);
                                        out.set(ct);
                                    }));
            if (!answered(latch, err) || out.get() == null) {
                return null;
            }
            byte[] ct = out.get();
            ByteBuffer buf = ByteBuffer.allocate(1 + iv.length + ct.length);
            buf.put((byte) iv.length);
            buf.put(iv);
            buf.put(ct);
            return buf.array();
        } catch (Exception e) {
            problem = ERROR + e;
            return null;
        }
    }

    public static byte[] unlockUnwrap(
            Activity activity, String namespace, byte[] iv, byte[] ciphertext) {
        byte[] password = unlockUnwrapOnce(activity, namespace, iv, ciphertext);
        if (password == null && ASK_AGAIN.equals(problem)) {
            password = unlockUnwrapOnce(activity, namespace, iv, ciphertext);
        }
        return password;
    }

    private static byte[] unlockUnwrapOnce(
            Activity activity, String namespace, byte[] iv, byte[] ciphertext) {
        if (iv == null
                || ciphertext == null
                || Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return null;
        }
        problem = "";
        try {
            SecretKey key = loadKey(namespace);
            if (key == null) {
                problem = KEY_GONE;
                return null;
            }
            Cipher cipher = Cipher.getInstance(TRANSFORMATION);
            GCMParameterSpec spec = new GCMParameterSpec(128, iv);
            cipher.init(Cipher.DECRYPT_MODE, key, spec);
            AtomicReference<byte[]> out = new AtomicReference<>();
            AtomicReference<String> err = new AtomicReference<>();
            CountDownLatch latch = new CountDownLatch(1);
            activity.runOnUiThread(
                    () ->
                            prompt(
                                    activity,
                                    cipher,
                                    latch,
                                    err,
                                    "biometric_prompt_title",
                                    c -> out.set(c.doFinal(ciphertext))));
            return answered(latch, err) ? out.get() : null;
        } catch (KeyPermanentlyInvalidatedException | UnrecoverableKeyException e) {
            problem = KEY_GONE;
            return null;
        } catch (Exception e) {
            problem = ERROR + e;
            return null;
        }
    }

    /** Wait for the person. False when there is no fingerprint; {@link #problem} says why. */
    private static boolean answered(CountDownLatch latch, AtomicReference<String> err)
            throws InterruptedException {
        try {
            if (!latch.await(AUTH_TIMEOUT_MS, TimeUnit.MILLISECONDS)) {
                // Left open, it would take a finger and do nothing.
                stopAsking();
                return false;
            }
        } finally {
            asking = null;
        }
        if (err.get() != null) {
            problem = err.get();
            return false;
        }
        return true;
    }

    private interface CipherOp {
        void run(Cipher cipher) throws Exception;
    }

    private static void prompt(
            Activity activity,
            Cipher cipher,
            CountDownLatch latch,
            AtomicReference<String> err,
            String title,
            CipherOp onSuccess) {
        BiometricPrompt.CryptoObject crypto = new BiometricPrompt.CryptoObject(cipher);
        BiometricPrompt.Builder builder =
                new BiometricPrompt.Builder(activity)
                        .setTitle(
                                GhalbolBootReceiver.text(
                                        activity, title, "Unlock GhalBol"));
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            // A recognised face is enough, without one more tap.
            builder.setConfirmationRequired(false);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG);
        }
        BiometricPrompt prompt =
                builder
                        .setNegativeButton(
                                GhalbolBootReceiver.text(
                                        activity, "biometric_use_password", "Use password"),
                                activity.getMainExecutor(),
                                (dialog, which) -> {
                                    err.set("");
                                    latch.countDown();
                                })
                        .build();
        CancellationSignal cancel = new CancellationSignal();
        asking = cancel;
        prompt.authenticate(
                crypto,
                cancel,
                activity.getMainExecutor(),
                new BiometricPrompt.AuthenticationCallback() {
                    @Override
                    public void onAuthenticationSucceeded(
                            BiometricPrompt.AuthenticationResult result) {
                        try {
                            onSuccess.run(result.getCryptoObject().getCipher());
                        } catch (Exception e) {
                            Log.w("GhalBol", "the key did not work after the fingerprint", e);
                            err.set(ASK_AGAIN);
                        }
                        latch.countDown();
                    }

                    @Override
                    public void onAuthenticationError(int errorCode, CharSequence errString) {
                        boolean closed =
                                errorCode == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED
                                        || errorCode == BiometricPrompt.BIOMETRIC_ERROR_CANCELED
                                        || errorCode == BiometricPrompt.BIOMETRIC_ERROR_TIMEOUT;
                        err.set(closed ? "" : String.valueOf(errString));
                        latch.countDown();
                    }

                    @Override
                    public void onAuthenticationFailed() {}
                });
    }

    private static void generateKey(String namespace) throws Exception {
        KeyGenerator kg = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER);
        KeyGenParameterSpec.Builder b =
                new KeyGenParameterSpec.Builder(
                        keyAlias(namespace),
                        KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setUserAuthenticationRequired(true);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // Timeout 0 = every use needs a fresh biometric (CryptoObject) auth.
            b.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG);
        }
        // A newly enrolled finger/face must not inherit access to the wrapped password.
        b.setInvalidatedByBiometricEnrollment(true);
        kg.init(b.build());
        kg.generateKey();
    }

    private static SecretKey loadKey(String namespace) throws Exception {
        KeyStore ks = KeyStore.getInstance(PROVIDER);
        ks.load(null);
        return (SecretKey) ks.getKey(keyAlias(namespace), null);
    }
}