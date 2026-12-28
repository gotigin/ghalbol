
    /** The save dialog made a document, but the process that had its content is gone. */
    private void removeEmptyDocument(int requestCode, int resultCode, Intent data) {
        // The codes that android_file_dialog.rs gives to new documents.
        if (requestCode < 0x7B00 || requestCode >= 0x7C00 || resultCode != RESULT_OK || data == null
                || data.getData() == null) {
            return;
        }
        try {
            android.provider.DocumentsContract.deleteDocument(getContentResolver(), data.getData());
        } catch (Exception e) {
            Log.w(LOG_TAG, "empty document not removed", e);
        }
    }
