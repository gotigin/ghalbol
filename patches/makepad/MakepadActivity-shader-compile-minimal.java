    /** Rust: the first screen waits for {@code count} programs, {@code ready} of them are there. */
    public void showFirstStartProgress(final int ready, final int count) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (mSurfaceCoverOverlay == null) {
                    return;
                }
                if (mShaderCompileScreen == null) {
                    mIsCoverWaitingForFirstFrame = true;
                    mSurfaceCoverOverlay.setAlpha(1.0f);
                    mSurfaceCoverOverlay.setVisibility(View.VISIBLE);
                    mSurfaceCoverOverlay.bringToFront();
                    mShaderCompileScreen = new MakepadShaderCompileScreen(MakepadActivity.this);
                    mShaderCompileScreen.applyColors(mAppBackgroundColor);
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
            mIsCoverWaitingForFirstFrame = false;
        }
    }

