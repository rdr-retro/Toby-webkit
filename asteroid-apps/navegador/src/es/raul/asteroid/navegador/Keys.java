package es.raul.asteroid.navegador;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import java.io.File;
import java.nio.file.Files;
import java.security.KeyStore;
import java.security.SecureRandom;
import java.util.Arrays;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

// La clave con la que se cifra la sesión. En el disco solo está cerrada con
// otra que no sale del almacén de claves del teléfono.
final class Keys {
    private static final String NAME = "toby-sesion", WAY = "AES/GCM/NoPadding";

    static byte[] session(Context c) {
        File file = new File(c.getFilesDir(), "clave");
        try {
            if (file.exists()) {
                byte[] all = Files.readAllBytes(file.toPath());
                Cipher open = Cipher.getInstance(WAY);
                open.init(Cipher.DECRYPT_MODE, lock(), new GCMParameterSpec(128, all, 0, 12));
                return open.doFinal(all, 12, all.length - 12);
            }
        } catch (Exception e) {
            // Con el almacén borrado, la sesión vieja ya no se puede abrir.
        }
        try {
            byte[] key = new byte[32];
            new SecureRandom().nextBytes(key);
            Cipher close = Cipher.getInstance(WAY);
            close.init(Cipher.ENCRYPT_MODE, lock());
            byte[] iv = close.getIV(), body = close.doFinal(key);
            byte[] all = Arrays.copyOf(iv, iv.length + body.length);
            System.arraycopy(body, 0, all, iv.length, body.length);
            Files.write(file.toPath(), all);
            return key;
        } catch (Exception e) {
            return new byte[0];
        }
    }

    private static SecretKey lock() throws Exception {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.getKey(NAME, null) instanceof SecretKey k) return k;
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new KeyGenParameterSpec.Builder(NAME, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
        return g.generateKey();
    }
}
