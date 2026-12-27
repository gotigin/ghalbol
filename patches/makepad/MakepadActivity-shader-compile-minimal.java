    /** Rust: the first screen waits for {@code count} programs, {@code ready} of them are there. */
    public void showFirstStartProgress(final int ready, final int count) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (mSurfaceCoverOverlay == null) {
                    return;
                }
                if (mShaderCompileScreen == null) {
                    mSurfaceCoverOverlay.setAlpha(1.0f);
                    mSurfaceCoverOverlay.setVisibility(View.VISIBLE);
                    mSurfaceCoverOverlay.bringToFront();
                    mShaderCompileScreen = new MakepadShaderCompileScreen(MakepadActivity.this);
                    // The theme's own: light, or dark on a dark phone.
                    android.util.TypedValue background = new android.util.TypedValue();
                    getTheme().resolveAttribute(android.R.attr.colorBackground, background, true);
                    mShaderCompileScreen.applyColors(background.data);
                    mSurfaceCoverOverlay.addView(mShaderCompileScreen, new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
                }
                mShaderCompileScreen.setProgress(ready, count);
            }
        });
    }

    private void removeShaderCompileScreen() {
        if (mShaderCompileScreen != null) {
            mSurfaceCoverOverlay.removeView(mShaderCompileScreen);
            mShaderCompileScreen = null;
        }
    }

