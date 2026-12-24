package dev.makepad.android;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.Drawable;
import android.util.DisplayMetrics;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;

/**
 * What the cover shows while the graphics driver compiles the programs of the first screen: the
 * app's icon, a sentence in the language chosen in Ghal Bol, and a bar that fills up.
 */
final class MakepadShaderCompileScreen extends ScrollView {
    /** A shorter wait shows only the launch picture behind this. */
    private static final int EXPLAIN_AFTER_MS = 700;

    private final TextView mNote;
    private final ProgressBar mBar;

    MakepadShaderCompileScreen(Context context) {
        super(context);
        setFillViewport(true);
        setFocusable(false);
        DisplayMetrics metrics = getResources().getDisplayMetrics();
        LinearLayout content = new LinearLayout(context);
        content.setOrientation(LinearLayout.VERTICAL);
        content.setGravity(Gravity.CENTER);
        int padding = Math.round(24 * metrics.density);
        content.setPadding(padding, padding, padding, padding);

        int iconId = context.getApplicationInfo().icon;
        if (iconId != 0) {
            Drawable icon =
                    getResources()
                            .getDrawableForDensity(
                                    iconId, DisplayMetrics.DENSITY_XXXHIGH, context.getTheme());
            ImageView iconView = new ImageView(context);
            iconView.setImageDrawable(icon);
            iconView.setImportantForAccessibility(IMPORTANT_FOR_ACCESSIBILITY_NO);
            int iconSize = Math.round(96 * metrics.density);
            LinearLayout.LayoutParams iconParams =
                    new LinearLayout.LayoutParams(iconSize, iconSize);
            iconParams.bottomMargin = Math.round(32 * metrics.density);
            content.addView(iconView, iconParams);
        }

        mNote = new TextView(context);
        mNote.setText(
                GhalbolBootReceiver.text(
                        context,
                        "first_start_note",
                        "Getting the app ready. This is only needed after installing or"
                                + " updating."));
        mNote.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        mNote.setGravity(Gravity.CENTER_HORIZONTAL);
        mNote.setMaxWidth(Math.round(320 * metrics.density));
        content.addView(
                mNote,
                new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        mBar = new ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal);
        LinearLayout.LayoutParams barParams =
                new LinearLayout.LayoutParams(
                        Math.round(240 * metrics.density), ViewGroup.LayoutParams.WRAP_CONTENT);
        barParams.topMargin = Math.round(20 * metrics.density);
        content.addView(mBar, barParams);
        addView(
                content,
                new ScrollView.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        setVisibility(INVISIBLE);
        postDelayed(
                new Runnable() {
                    @Override
                    public void run() {
                        setVisibility(VISIBLE);
                        announceForAccessibility(mNote.getText());
                    }
                },
                EXPLAIN_AFTER_MS);
    }

    void setProgress(int ready, int count) {
        mBar.setMax(count);
        mBar.setProgress(ready);
    }

    /** The launch picture has an icon of its own, so nothing of it may shine through. */
    void applyColors(int backgroundColor) {
        setBackgroundColor(backgroundColor | 0xFF000000);
        float luma =
                (0.2126f * Color.red(backgroundColor)
                                + 0.7152f * Color.green(backgroundColor)
                                + 0.0722f * Color.blue(backgroundColor))
                        / 255f;
        int color = luma > 0.5f ? 0xFF1F2328 : 0xFFF2F2F2;
        mNote.setTextColor(color);
        mBar.setProgressTintList(ColorStateList.valueOf(color));
        mBar.setProgressBackgroundTintList(ColorStateList.valueOf(color));
    }
}
