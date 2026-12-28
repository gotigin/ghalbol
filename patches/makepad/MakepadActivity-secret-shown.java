
    private boolean mSecretShown;
    private boolean mInFront;

    /** While the private key is on the screen, the list of recent apps gets no picture of it. */
    public void secretShown(final boolean shown) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                mSecretShown = shown;
                // On the way out Android may not have taken its picture yet: see comesToFront.
                if (shown || mInFront) {
                    allowRecentsPicture();
                }
            }
        });
    }

    private void allowRecentsPicture() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            setRecentsScreenshotEnabled(!mSecretShown);
        } else if (!mSecretShown) {
            getWindow().clearFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE);
        }
    }

    private void leavesFront() {
        mInFront = false;
        // Older Android versions know only this flag. It would also forbid the person's own screenshots,
        // so it is there only on the way out.
        if (mSecretShown && Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            getWindow().addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE);
        }
    }

    private void comesToFront() {
        mInFront = true;
        allowRecentsPicture();
    }
