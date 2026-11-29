
    public void showShaderCompileScreen() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (mSurfaceCoverOverlay == null || mShaderCompileScreen != null) {
                    return;
                }
                mIsCoverWaitingForFirstFrame = true;
                mSurfaceCoverOverlay.setVisibility(View.VISIBLE);
                mShaderCompileScreen = new MakepadShaderCompileScreen(MakepadActivity.this);
                try {
                    mShaderCompileScreen.applyColors(mAppBackgroundColor);
                } catch (Throwable ignored) {}
                mSurfaceCoverOverlay.addView(mShaderCompileScreen, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            }
        });
    }

    private void removeShaderCompileScreen() {
        final MakepadShaderCompileScreen compileScreen = mShaderCompileScreen;
        if (compileScreen == null) {
            return;
        }
        mShaderCompileScreen = null;
        mIsCoverWaitingForFirstFrame = false;
        ViewGroup parent = (ViewGroup) compileScreen.getParent();
        if (parent != null) {
            parent.removeView(compileScreen);
        }
    }

