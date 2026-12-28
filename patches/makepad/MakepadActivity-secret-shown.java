
    private boolean mSecretShown;
    /** Something else is in front, or about to be: a pause comes before the focus is lost. */
    private boolean mSecretAway;
    private View mSecretCover;
    private final Runnable mUncoverSecret = new Runnable() {
        @Override
        public void run() {
            mSecretAway = false;
            if (mSecretCover != null) {
                mRootLayout.removeView(mSecretCover);
                mSecretCover = null;
            }
            allowRecentsPicture(!mSecretShown);
        }
    };

    /** While the private key is on the screen, the list of recent apps must not show it. */
    public void secretShown(final boolean shown) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                mSecretShown = shown;
                // Allowed again only in front: on the way out Android may not have taken it yet.
                if (shown || !mSecretAway) {
                    allowRecentsPicture(!shown);
                }
                if (shown && !hasWindowFocus()) {
                    coverSecret();
                }
            }
        });
    }

    /** Home takes the picture for that list before the cover is drawn. */
    private void allowRecentsPicture(boolean allowed) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            setRecentsScreenshotEnabled(allowed);
        } else if (allowed) {
            getWindow().clearFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE);
        } else {
            // Older versions know only this, which also forbids a screenshot of the key. On the way out it
            // would come too late.
            getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE);
        }
    }

    /**
     * Opened directly, that list shows the living window at first, so the key is covered as soon as
     * something else is in front. From Android 13 on the person's own screenshots stay possible.
     */
    private void coverSecret() {
        mSecretAway = true;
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
