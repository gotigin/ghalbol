package dev.makepad.android;

import android.app.Activity;
import android.app.KeyguardManager;
import android.content.Context;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.os.Build;
import android.os.CancellationSignal;

import java.nio.ByteBuffer;
import java.security.KeyStore;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import android.security.keystore.KeyGenParameterSpec;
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
        KeyguardManager km = (KeyguardManager) context.getSystemService(Context.KEYGUARD_SERVICE);
        return km != null && km.isDeviceSecure();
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
        if (password == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return null;
        }
        deleteKey(activity, namespace);
        try {
            generateKey(namespace);
        } catch (Exception e) {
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
                                    c -> {
                                        byte[] ct = c.doFinal(pwd);
                                        out.set(ct);
                                    }));
            if (!latch.await(AUTH_TIMEOUT_MS, TimeUnit.MILLISECONDS)) {
                return null;
            }
            if (err.get() != null || out.get() == null) {
                return null;
            }
            byte[] ct = out.get();
            ByteBuffer buf = ByteBuffer.allocate(1 + iv.length + ct.length);
            buf.put((byte) iv.length);
            buf.put(iv);
            buf.put(ct);
            return buf.array();
        } catch (Exception e) {
            return null;
        }
    }

    public static byte[] unlockUnwrap(
            Activity activity, String namespace, byte[] iv, byte[] ciphertext) {
        if (iv == null
                || ciphertext == null
                || Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            return null;
        }
        try {
            SecretKey key = loadKey(namespace);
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
                                    c -> out.set(c.doFinal(ciphertext))));
            if (!latch.await(AUTH_TIMEOUT_MS, TimeUnit.MILLISECONDS)) {
                return null;
            }
            if (err.get() != null) {
                return null;
            }
            return out.get();
        } catch (Exception e) {
            return null;
        }
    }

    private interface CipherOp {
        void run(Cipher cipher) throws Exception;
    }

    private static void prompt(
            Activity activity,
            Cipher cipher,
            CountDownLatch latch,
            AtomicReference<String> err,
            CipherOp onSuccess) {
        BiometricPrompt.CryptoObject crypto = new BiometricPrompt.CryptoObject(cipher);
        BiometricPrompt.Builder builder =
                new BiometricPrompt.Builder(activity)
                        .setTitle(
                                GhalbolBootReceiver.text(
                                        activity, "biometric_prompt_title", "Unlock Ghal Bol"))
                        .setSubtitle(
                                GhalbolBootReceiver.text(
                                        activity,
                                        "biometric_prompt_subtitle",
                                        "Confirm with biometrics"));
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
                                    err.set("cancelled");
                                    latch.countDown();
                                })
                        .build();
        CancellationSignal cancel = new CancellationSignal();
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
                            err.set(e.getMessage());
                        }
                        latch.countDown();
                    }

                    @Override
                    public void onAuthenticationError(int errorCode, CharSequence errString) {
                        err.set(errString.toString());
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