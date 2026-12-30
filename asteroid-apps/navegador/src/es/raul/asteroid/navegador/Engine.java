package es.raul.asteroid.navegador;

import android.view.Surface;

// El navegador entero está en Rust (desktop/phone.rs). Esto son sus puertas.
final class Engine {
    static { System.loadLibrary("toby"); }

    static native void start(String files, String cache, byte[] key, String url, int w, int h, float scale);
    static native void surface(Surface surface, int w, int h, float scale);
    static native void touch(int kind, float x, float y);
    static native void key(int what, boolean ctrl, boolean alt, boolean shift);
    static native int state();
    static native String copied();
    static native void clip(String text);
    static native void keep();

    // Los mismos números que la lista de phone.rs.
    static final int BACKSPACE = -1, RETURN = -2, TAB = -3, ESCAPE = -4, DELETE = -5, LEFT = -6, RIGHT = -7,
        UP = -8, DOWN = -9, HOME = -10, END = -11, PAGE_UP = -12, PAGE_DOWN = -13;

    static void write(CharSequence text) {
        text.codePoints().forEach(c -> key(c, false, false, false));
    }
}
