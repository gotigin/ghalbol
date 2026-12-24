
    /** The app left a screen with a password or private key field. */
    public void leaveSecretField() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (view != null) {
                    view.leaveSecretField();
                }
            }
        });
    }
