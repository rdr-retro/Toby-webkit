package es.raul.asteroid.navegador;

import android.app.Activity;
import android.content.Intent;
import android.graphics.Color;
import android.graphics.Typeface;
import android.os.Bundle;
import android.net.Uri;
import android.text.SpannableString;
import android.text.Spanned;
import android.text.method.LinkMovementMethod;
import android.text.style.*;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.*;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;
import java.util.ArrayList;
import java.util.concurrent.*;

public final class WebActivity extends Activity {
    private static final String HOME = "about:inicio";
    private final ArrayList<String> history = new ArrayList<>();
    private final ExecutorService worker = Executors.newSingleThreadExecutor(
        job -> new Thread(null, job, "Toby-Rust", 32L * 1024 * 1024));
    private Future<?> pending;
    private int generation;
    private int position = -1;
    private EditText address;
    private ProgressBar progress;
    private ScrollView scroll;
    private TextView page;
    private float density;

    private int dp(int value) { return Math.round(density * value); }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        density = getResources().getDisplayMetrics().density;
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            android.graphics.Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.ime());
            view.setPadding(bars.left, bars.top, bars.right, bars.bottom);
            return WindowInsets.CONSUMED;
        });
        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setBackgroundColor(0xffeff4fa);
        bar.addView(button("‹", R.string.back, v -> onBackPressed()));
        address = new EditText(this);
        address.setSingleLine(true);
        address.setTextSize(16);
        address.setHint(R.string.address);
        address.setSelectAllOnFocus(true);
        address.setBackgroundColor(Color.TRANSPARENT);
        address.setInputType(EditorInfo.TYPE_CLASS_TEXT | EditorInfo.TYPE_TEXT_VARIATION_URI);
        address.setImeOptions(EditorInfo.IME_ACTION_GO);
        address.setOnEditorActionListener((v, action, event) -> {
            String text = v.getText().toString().trim();
            if (text.isEmpty()) return true;
            if (!isPage(text) && !HOME.equals(text)) {
                text = text.contains(".") && !text.contains(" ") && !text.contains("://")
                    ? "https://" + text : "https://html.duckduckgo.com/html/?q=" + Uri.encode(text);
            }
            visit(text);
            return true;
        });
        bar.addView(address, new LinearLayout.LayoutParams(0, dp(52), 1));
        bar.addView(button("↻", R.string.reload, v -> load()));
        bar.addView(button("⌂", R.string.home, v -> visit(HOME)));
        root.addView(bar);
        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setIndeterminate(true);
        root.addView(progress, new LinearLayout.LayoutParams(-1, dp(3)));
        scroll = new ScrollView(this);
        scroll.setFillViewport(true);
        page = new TextView(this);
        page.setTextColor(0xff202530);
        page.setTextSize(16);
        page.setLineSpacing(dp(2), 1.1f);
        page.setPadding(dp(18), dp(18), dp(18), dp(24));
        page.setMovementMethod(LinkMovementMethod.getInstance());
        scroll.addView(page, new ScrollView.LayoutParams(-1, -2));
        root.addView(scroll, new LinearLayout.LayoutParams(-1, 0, 1));
        setContentView(root);
        if (state != null && state.getStringArrayList("history") != null) {
            history.addAll(state.getStringArrayList("history"));
            position = state.getInt("position");
            load();
        } else {
            open(getIntent());
        }
    }

    private TextView button(String symbol, int description, View.OnClickListener action) {
        TextView b = new TextView(this);
        b.setText(symbol);
        b.setTextSize(25);
        b.setTextColor(0xff173d79);
        b.setGravity(Gravity.CENTER);
        b.setContentDescription(getString(description));
        b.setLayoutParams(new LinearLayout.LayoutParams(dp(46), dp(52)));
        b.setOnClickListener(action);
        return b;
    }

    private static boolean isPage(String url) {
        return url != null && (url.startsWith("https://") || url.startsWith("http://"));
    }

    private void open(Intent intent) {
        String url = intent == null ? null : intent.getDataString();
        visit(isPage(url) ? url : HOME);
    }

    private void visit(String url) {
        if (!HOME.equals(url) && !isPage(url)) return;
        if (url.length() > 8192) {
            Toast.makeText(this, "Dirección demasiado larga", Toast.LENGTH_SHORT).show();
            return;
        }
        while (history.size() > position + 1) history.remove(history.size() - 1);
        if (position < 0 || !history.get(position).equals(url)) history.add(url);
        if (history.size() > 20) history.remove(0);
        position = history.size() - 1;
        load();
    }

    private void load() {
        final String url = history.get(position);
        final int request = ++generation;
        if (pending != null) pending.cancel(true);
        address.setText(url);
        address.clearFocus();
        getSystemService(InputMethodManager.class).hideSoftInputFromWindow(address.getWindowToken(), 0);
        scroll.setBackgroundColor(Color.WHITE);
        page.setText("");
        progress.setVisibility(View.VISIBLE);
        int width = (int) (getResources().getDisplayMetrics().widthPixels / density);
        int height = (int) (getResources().getDisplayMetrics().heightPixels / density);
        pending = worker.submit(() -> {
            try {
                JSONObject result = new JSONObject(Engine.load(url, width, height));
                if (result.has("error")) throw new JSONException(result.getString("error"));
                SpannableString content = styled(result);
                String actual = result.getString("url");
                if (actual.length() > 8192) throw new JSONException("Dirección demasiado larga");
                int bg = result.getInt("background");
                runOnUiThread(() -> {
                    if (generation != request) return;
                    progress.setVisibility(View.INVISIBLE);
                    history.set(position, actual);
                    if (!address.hasFocus()) address.setText(actual);
                    scroll.setBackgroundColor(bg);
                    page.setText(content.length() == 0 ? "Sin contenido de texto disponible." : content);
                    scroll.scrollTo(0, 0);
                });
            } catch (Exception | LinkageError e) {
                runOnUiThread(() -> {
                    if (generation != request) return;
                    progress.setVisibility(View.INVISIBLE);
                    page.setText("No se pudo abrir la página.\n\n" + e.getMessage());
                });
            }
        });
    }

    private SpannableString styled(JSONObject result) throws JSONException {
        SpannableString text = new SpannableString(result.getString("text"));
        final int mode = Spanned.SPAN_EXCLUSIVE_EXCLUSIVE;
        JSONArray runs = result.getJSONArray("runs");
        for (int i = 0; i < runs.length(); i++) {
            JSONArray run = runs.getJSONArray(i);
            int a = run.getInt(0), b = run.getInt(1);
            if (a >= b) continue;
            text.setSpan(new ForegroundColorSpan(run.getInt(2)), a, b, mode);
            text.setSpan(new RelativeSizeSpan((float) run.getDouble(3) / 16f), a, b, mode);
            if (run.getBoolean(4)) text.setSpan(new StyleSpan(Typeface.BOLD), a, b, mode);
            if (run.getBoolean(5)) text.setSpan(new UnderlineSpan(), a, b, mode);
            if (run.getBoolean(6)) text.setSpan(new StrikethroughSpan(), a, b, mode);
        }
        JSONArray links = result.getJSONArray("links");
        for (int i = 0; i < links.length(); i++) {
            JSONArray link = links.getJSONArray(i);
            String url = link.getString(2);
            if (link.getInt(0) >= link.getInt(1)) continue;
            text.setSpan(new ClickableSpan() {
                @Override public void onClick(View widget) { visit(url); }
            }, link.getInt(0), link.getInt(1), mode);
        }
        return text;
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        open(intent);
    }
    @Override protected void onSaveInstanceState(Bundle state) {
        super.onSaveInstanceState(state);
        state.putStringArrayList("history", history);
        state.putInt("position", position);
    }
    @Override protected void onDestroy() {
        generation++;
        worker.shutdownNow();
        super.onDestroy();
    }
    @Override public void onBackPressed() {
        if (position > 0) { position--; load(); } else super.onBackPressed();
    }
}
