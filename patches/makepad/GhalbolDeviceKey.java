package dev.makepad.android;

import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Locks a few bytes with a key that never leaves this phone's Android Keystore. Unlike {@link
 * GhalbolBiometricHelper} it asks nobody: it serves people who chose that GhalBol does not ask on
 * this device. Called from {@code device_key.rs}.
 */
public final class GhalbolDeviceKey {
    private GhalbolDeviceKey() {}

    private static final String PROVIDER = "AndroidKeyStore";
    private static final String TRANSFORMATION = "AES/GCM/NoPadding";

    private static String alias(String namespace) {
        return "ghalbol.device.v1." + namespace;
    }

    /** {@code [iv length (1)][iv][ciphertext]}, with a new key in place of an earlier one. */
    public static byte[] seal(String namespace, byte[] plain) throws Exception {
        KeyGenerator maker = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER);
        // Usable while the screen is locked: after a restart messages and calls arrive by themselves.
        maker.init(
                new KeyGenParameterSpec.Builder(
                                alias(namespace),
                                KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                        .setKeySize(256)
                        .build());
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.ENCRYPT_MODE, maker.generateKey());
        cipher.updateAAD(namespace.getBytes(StandardCharsets.UTF_8));
        byte[] iv = cipher.getIV();
        byte[] locked = cipher.doFinal(plain);
        return ByteBuffer.allocate(1 + iv.length + locked.length)
                .put((byte) iv.length)
                .put(iv)
                .put(locked)
                .array();
    }

    public static byte[] open(String namespace, byte[] sealed) throws Exception {
        SecretKey key = (SecretKey) store().getKey(alias(namespace), null);
        if (key == null) {
            throw new IllegalStateException("no key");
        }
        int iv = sealed[0];
        Cipher cipher = Cipher.getInstance(TRANSFORMATION);
        cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, sealed, 1, iv));
        cipher.updateAAD(namespace.getBytes(StandardCharsets.UTF_8));
        return cipher.doFinal(sealed, 1 + iv, sealed.length - 1 - iv);
    }

    public static byte[] forget(String namespace, byte[] nothing) throws Exception {
        store().deleteEntry(alias(namespace));
        return nothing;
    }

    /** Whether this device may not ask: without a key there is nothing to open. */
    static boolean isKept() {
        try {
            for (String name : java.util.Collections.list(store().aliases())) {
                if (name.startsWith(alias(""))) {
                    return true;
                }
            }
        } catch (Exception e) {
            android.util.Log.w("ghalbol", "device key: " + e);
        }
        return false;
    }

    private static KeyStore store() throws Exception {
        KeyStore store = KeyStore.getInstance(PROVIDER);
        store.load(null);
        return store;
    }
}
