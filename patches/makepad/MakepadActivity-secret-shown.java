
    private boolean mSecretShown;
    private View mSecretCover;
    private final Runnable mUncoverSecret = new Runnable() {
        @Override
        public void run() {
            if (mSecretCover != null) {
                mRootLayout.removeView(mSecretCover);
                mSecretCover = null;
            }
        }
    };

    /** While the private key is on the screen, the list of recent apps must not show it. */
    public void secretShown(final boolean shown) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                mSecretShown = shown;
                if (shown && !hasWindowFocus()) {
                    coverSecret();
                }
            }
        });
    }

    /**
     * That list shows the living window at first and a picture of it later, so the key is covered as
     * soon as something else is in front. The person's own screenshots stay possible.
     */
    private void coverSecret() {
        mRootLayout.removeCallbacks(mUncoverSecret);
        if (!mSecretShown || mSecretCover != null) {
            return;
        }
        mSecretCover = new View(this);
        mSecretCover.setBackgroundColor(0xFF808080);
        mRootLayout.addView(mSecretCover, new FrameLayout.LayoutParams(
            FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
    }

    private void uncoverSecret() {
        // The app has taken the key off the screen if it was in the background; let it draw that first.
        mRootLayout.removeCallbacks(mUncoverSecret);
        mRootLayout.postDelayed(mUncoverSecret, 300);
    }
