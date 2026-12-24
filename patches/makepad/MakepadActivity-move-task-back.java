
    /** Soft Back with nothing left to pop: background the task (Home), don't kill the session. */
    public void moveTaskToBackFromNative() {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                moveTaskToBack(true);
            }
        });
    }
