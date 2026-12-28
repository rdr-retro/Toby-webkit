package es.raul.asteroid.navegador;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;

// The host provides byte transport only. Rust parses and evaluates each document.
final class Engine {
    static { System.loadLibrary("toby"); }
    private static native String render(String url, int width, int height);

    private int remaining = 12 * 1024 * 1024;
    private int requests = 32;
    private final long deadline = System.nanoTime() + 30_000_000_000L;
    private static final ThreadLocal<Engine> active = new ThreadLocal<>();

    static String load(String url, int width, int height) {
        active.set(new Engine());
        try {
            return render(url, width, height);
        } finally {
            active.remove();
        }
    }

    private static byte[] fetch(String url, boolean follow) {
        try {
            return active.get().download(new URL(url), follow);
        } catch (IOException | RuntimeException e) {
            String message = String.valueOf(e.getMessage()).replace('\n', ' ').replace('\r', ' ');
            return ("0\n" + message + "\n\n").getBytes(StandardCharsets.UTF_8);
        }
    }

    private int timeout(int limit) throws IOException {
        long left = (deadline - System.nanoTime()) / 1_000_000;
        if (left <= 0 || Thread.currentThread().isInterrupted())
            throw new IOException("Carga interrumpida");
        return (int) Math.min(limit, left);
    }

    private byte[] download(URL url, boolean follow) throws IOException {
        for (int hop = 0; hop < 6; hop++) {
            if (--requests < 0 || remaining <= 0) throw new IOException("Página demasiado grande");
            if (!("https".equals(url.getProtocol()) || "http".equals(url.getProtocol()))
                    || url.getHost().isEmpty() || url.getUserInfo() != null)
                throw new IOException("Dirección no admitida");
            HttpURLConnection conn = (HttpURLConnection) url.openConnection();
            try {
                conn.setInstanceFollowRedirects(false);
                conn.setConnectTimeout(timeout(5000));
                conn.setReadTimeout(timeout(12000));
                conn.setRequestProperty("User-Agent", "TobyNav/1.2 (Android; ASTEROID)");
                conn.setRequestProperty("Accept-Language", "es,en;q=0.7");
                int code = conn.getResponseCode();
                String location = conn.getHeaderField("Location");
                if (location == null) location = "";
                if (follow && !location.isEmpty() && (code == 301 || code == 302 ||
                        code == 303 || code == 307 || code == 308)) {
                    url = new URL(url, location);
                    continue;
                }
                String mime = conn.getContentType();
                if (mime == null) mime = "";
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                out.write((code + "\n" + mime + "\n" + location + "\n").getBytes(StandardCharsets.UTF_8));
                if (code >= 200 && code < 300) {
                    try (InputStream in = conn.getInputStream()) {
                        byte[] buffer = new byte[16384];
                        int n;
                        while ((n = in.read(buffer)) != -1) {
                            timeout(12000);
                            remaining -= n;
                            if (remaining < 0 || out.size() + n > 6 * 1024 * 1024)
                                throw new IOException("Recurso demasiado grande");
                            out.write(buffer, 0, n);
                        }
                    }
                }
                return out.toByteArray();
            } finally {
                conn.disconnect();
            }
        }
        throw new IOException("Demasiadas redirecciones");
    }
}
