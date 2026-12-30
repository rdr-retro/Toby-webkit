package es.raul.asteroid.navegador;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Insets;
import android.os.Bundle;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.widget.FrameLayout;
import android.widget.Toast;

// Pone la pantalla y pregunta de vez en cuando qué necesita el navegador.
public final class WebActivity extends Activity {
    private ScreenView screen;
    private boolean started, visible;
    private String asked = "";
    private final Runnable look = this::look;

    @Override protected void onCreate(Bundle old) {
        super.onCreate(old);
        if (old == null) asked = address(getIntent());
        screen = new ScreenView(this);
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.rgb(0xf3, 0xf6, 0xfb));
        root.addView(screen, new FrameLayout.LayoutParams(-1, -1));
        getWindow().setDecorFitsSystemWindows(false);
        // La página termina donde empiezan las barras y el teclado.
        root.setOnApplyWindowInsetsListener((v, in) -> {
            Insets i = in.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            v.setPadding(i.left, i.top, i.right, i.bottom);
            return WindowInsets.CONSUMED;
        });
        setContentView(root);
        int light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        getWindow().getInsetsController().setSystemBarsAppearance(light, light);
        getWindow().setStatusBarColor(Color.TRANSPARENT);
        screen.requestFocus();
    }

    // Solo direcciones de la web: otra app no puede abrir nada más.
    private static String address(Intent i) {
        String u = i == null || !Intent.ACTION_VIEW.equals(i.getAction()) ? null : i.getDataString();
        return u != null && (u.startsWith("https://") || u.startsWith("http://")) ? u : "";
    }

    void ready(int w, int h) {
        if (started) return;
        started = true;
        Engine.start(getFilesDir().getPath(), getCacheDir().getPath(), Keys.session(this), asked, w, h, screen.scale());
        asked = "";
    }

    @Override protected void onNewIntent(Intent i) {
        super.onNewIntent(i);
        String url = address(i);
        if (url.isEmpty()) return;
        if (started) Engine.start("", "", new byte[0], url, screen.getWidth(), screen.getHeight(), screen.scale());
        else asked = url;
    }

    private void look() {
        if (!visible) return;
        if (started) {
            int s = Engine.state();
            if ((s & 8) != 0) { finishAndRemoveTask(); System.exit(0); }
            screen.typing((s & 1) != 0);
            if ((s & 4) != 0) {
                String text = Engine.copied();
                getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Toby", text));
                // Desde Android 13 ya lo dice el propio sistema.
                if (android.os.Build.VERSION.SDK_INT < 33) Toast.makeText(this, "Copiado", Toast.LENGTH_SHORT).show();
            }
        }
        screen.postDelayed(look, 100);
    }

    @Override protected void onResume() { super.onResume(); visible = true; screen.removeCallbacks(look); screen.post(look); }
    @Override protected void onPause() { super.onPause(); visible = false; if (started) new Thread(Engine::keep).start(); }

    // El portapapeles solo se puede leer con la ventana delante.
    @Override public void onWindowFocusChanged(boolean on) {
        super.onWindowFocusChanged(on);
        if (!on) return;
        ClipData c = getSystemService(ClipboardManager.class).getPrimaryClip();
        if (c != null && c.getItemCount() > 0) Engine.clip(c.getItemAt(0).coerceToText(this).toString());
    }

    @Override public void onBackPressed() {
        if (started && (Engine.state() & 2) != 0) Engine.key(Engine.LEFT, false, true, false);
        else moveTaskToBack(true);
    }
}
