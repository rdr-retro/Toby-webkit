package es.raul.asteroid.navegador;

import android.content.Context;
import android.text.InputType;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.VelocityTracker;
import android.view.ViewConfiguration;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
import android.widget.OverScroller;

// Donde pinta el navegador. Convierte los dedos en ratón y el teclado en teclas.
final class ScreenView extends SurfaceView implements SurfaceHolder.Callback {
    private final int slop;
    private final OverScroller fling;
    private VelocityTracker speed;
    private float downX, downY, lastY;
    private int flingY;
    // 0: aún no se sabe; 1: desplazando; 2: eligiendo texto; 3: varios dedos.
    private int mode;
    private boolean typing;
    private final Runnable hold = this::pick;
    private final Runnable glide = this::glide;

    ScreenView(Context c) {
        super(c);
        slop = ViewConfiguration.get(c).getScaledTouchSlop();
        fling = new OverScroller(c);
        setFocusable(true);
        setFocusableInTouchMode(true);
        getHolder().addCallback(this);
    }

    float scale() { return getResources().getDisplayMetrics().density; }

    @Override public void surfaceCreated(SurfaceHolder h) { }
    @Override public void surfaceChanged(SurfaceHolder h, int format, int w, int hh) {
        Engine.surface(h.getSurface(), w, hh, scale());
        ((WebActivity) getContext()).ready(w, hh);
    }
    @Override public void surfaceDestroyed(SurfaceHolder h) { Engine.surface(null, 0, 0, scale()); }

    private void pick() {
        mode = 2;
        performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
        Engine.touch(0, downX, downY);
        Engine.touch(1, downX, downY);
    }

    private void glide() {
        if (!fling.computeScrollOffset()) return;
        int y = fling.getCurrY();
        Engine.touch(3, 0, y - flingY);
        flingY = y;
        postOnAnimation(glide);
    }

    @Override public boolean performClick() { return super.performClick(); }

    @Override public boolean onTouchEvent(MotionEvent e) {
        float x = e.getX(), y = e.getY();
        switch (e.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                // Tocar mientras se desliza solo lo para, no pulsa.
                mode = fling.isFinished() ? 0 : 1;
                fling.forceFinished(true);
                removeCallbacks(glide);
                downX = x; downY = lastY = y;
                speed = VelocityTracker.obtain();
                speed.addMovement(e);
                Engine.touch(0, x, y);
                if (mode == 0) postDelayed(hold, ViewConfiguration.getLongPressTimeout());
                return true;
            case MotionEvent.ACTION_POINTER_DOWN:
                removeCallbacks(hold);
                if (mode == 2) Engine.touch(2, x, y);
                mode = 3;
                return true;
            case MotionEvent.ACTION_MOVE:
                if (speed != null) speed.addMovement(e);
                if (mode == 0 && Math.hypot(x - downX, y - downY) > slop) {
                    removeCallbacks(hold);
                    mode = 1;
                    lastY = y;
                }
                if (mode == 1 && y != lastY) { Engine.touch(3, 0, y - lastY); lastY = y; }
                if (mode == 2) Engine.touch(0, x, y);
                return true;
            case MotionEvent.ACTION_UP:
                removeCallbacks(hold);
                if (mode == 0) {
                    performClick();
                    Engine.touch(1, downX, downY);
                    Engine.touch(2, downX, downY);
                    // El teclado puede estar escondido con el campo aún elegido.
                    postDelayed(() -> { if (typing) keyboard(true); }, 180);
                } else if (mode == 1 && speed != null) {
                    speed.addMovement(e);
                    speed.computeCurrentVelocity(1000, ViewConfiguration.get(getContext()).getScaledMaximumFlingVelocity());
                    float v = speed.getYVelocity();
                    if (Math.abs(v) > ViewConfiguration.get(getContext()).getScaledMinimumFlingVelocity()) {
                        flingY = 0;
                        fling.fling(0, 0, 0, (int) v, 0, 0, Integer.MIN_VALUE, Integer.MAX_VALUE);
                        postOnAnimation(glide);
                    }
                } else if (mode == 2) {
                    Engine.touch(2, x, y);
                    // Lo que se ha elegido con el dedo queda copiado.
                    if (Math.hypot(x - downX, y - downY) > slop) Engine.key('c', true, false, false);
                }
                // sigue
            case MotionEvent.ACTION_CANCEL:
                removeCallbacks(hold);
                if (e.getActionMasked() == MotionEvent.ACTION_CANCEL && mode == 2) Engine.touch(2, x, y);
                if (speed != null) speed.recycle();
                speed = null;
                return true;
        }
        return super.onTouchEvent(e);
    }

    void typing(boolean on) {
        if (on == typing) return;
        typing = on;
        keyboard(on);
    }

    private void keyboard(boolean on) {
        InputMethodManager m = getContext().getSystemService(InputMethodManager.class);
        if (on) { requestFocus(); m.showSoftInput(this, 0); } else m.hideSoftInputFromWindow(getWindowToken(), 0);
    }

    @Override public boolean onCheckIsTextEditor() { return true; }

    @Override public InputConnection onCreateInputConnection(EditorInfo info) {
        // Sin sugerencias: lo que se escribe puede ser una contraseña, y el
        // teclado no debe aprenderlo.
        info.inputType = InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
        info.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING | EditorInfo.IME_ACTION_GO;
        return new BaseInputConnection(this, false) {
            private String half = "";
            @Override public boolean setComposingText(CharSequence text, int at) {
                // Solo cambia lo que ya no es igual.
                String now = text.toString();
                int same = 0;
                while (same < half.length() && same < now.length() && half.charAt(same) == now.charAt(same)) same++;
                if (same > 0 && Character.isHighSurrogate(now.charAt(same - 1))) same--;
                erase(half.codePointCount(same, half.length()));
                Engine.write(now.substring(same));
                half = now;
                return true;
            }
            @Override public boolean finishComposingText() { half = ""; return true; }
            @Override public boolean commitText(CharSequence text, int at) {
                setComposingText(text, at);
                half = "";
                return true;
            }
            @Override public boolean deleteSurroundingText(int before, int after) {
                erase(before);
                for (int i = 0; i < after; i++) Engine.key(Engine.DELETE, false, false, false);
                return true;
            }
            @Override public boolean performEditorAction(int action) { Engine.key(Engine.RETURN, false, false, false); return true; }
            private void erase(int n) { for (int i = 0; i < n; i++) Engine.key(Engine.BACKSPACE, false, false, false); }
        };
    }

    @Override public boolean onKeyDown(int code, KeyEvent e) {
        int key;
        switch (code) {
            case KeyEvent.KEYCODE_DEL: key = Engine.BACKSPACE; break;
            case KeyEvent.KEYCODE_ENTER: case KeyEvent.KEYCODE_NUMPAD_ENTER: key = Engine.RETURN; break;
            case KeyEvent.KEYCODE_TAB: key = Engine.TAB; break;
            case KeyEvent.KEYCODE_ESCAPE: key = Engine.ESCAPE; break;
            case KeyEvent.KEYCODE_FORWARD_DEL: key = Engine.DELETE; break;
            case KeyEvent.KEYCODE_DPAD_LEFT: key = Engine.LEFT; break;
            case KeyEvent.KEYCODE_DPAD_RIGHT: key = Engine.RIGHT; break;
            case KeyEvent.KEYCODE_DPAD_UP: key = Engine.UP; break;
            case KeyEvent.KEYCODE_DPAD_DOWN: key = Engine.DOWN; break;
            case KeyEvent.KEYCODE_MOVE_HOME: key = Engine.HOME; break;
            case KeyEvent.KEYCODE_MOVE_END: key = Engine.END; break;
            case KeyEvent.KEYCODE_PAGE_UP: key = Engine.PAGE_UP; break;
            case KeyEvent.KEYCODE_PAGE_DOWN: key = Engine.PAGE_DOWN; break;
            default:
                key = e.getUnicodeChar(e.getMetaState() & ~KeyEvent.META_CTRL_MASK);
                if (key <= 0) return super.onKeyDown(code, e);
        }
        Engine.key(key, e.isCtrlPressed(), e.isAltPressed() && key < 0, e.isShiftPressed());
        return true;
    }
}
