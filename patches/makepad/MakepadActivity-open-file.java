
    /** Show one file of the app's private storage in another app. False when no app can. */
    public boolean openPrivateFile(String path) {
        java.io.File file = new java.io.File(path);
        String name = file.getName();
        String ext = name.substring(name.lastIndexOf('.') + 1).toLowerCase(java.util.Locale.ROOT);
        String type = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext);
        if (type == null) {
            type = "application/octet-stream";
        }
        try {
            startActivity(new Intent(Intent.ACTION_VIEW)
                .setDataAndType(OpenFileProvider.share(this, file, type), type)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION));
            return true;
        } catch (android.content.ActivityNotFoundException e) {
            return false;
        }
    }

    /**
     * Lets another app read the one file opened last, and nothing else. Android refuses to hand
     * out a plain path, and other apps cannot read this app's folder anyway. Nested here because
     * cargo-makepad compiles a fixed list of Java files.
     */
    public static final class OpenFileProvider extends android.content.ContentProvider {
        private static java.io.File sFile;
        private static Uri sUri;
        private static String sType;

        static synchronized Uri share(Context context, java.io.File file, String type) {
            sFile = file;
            sType = type;
            // The random part keeps an earlier permission from reaching a later file.
            sUri = new Uri.Builder()
                .scheme("content")
                .authority(context.getPackageName() + ".openfile")
                .appendPath(java.util.UUID.randomUUID().toString())
                .appendPath(file.getName())
                .build();
            return sUri;
        }

        private static synchronized java.io.File fileOf(Uri uri) {
            return uri.equals(sUri) ? sFile : null;
        }

        @Override
        public boolean onCreate() {
            return true;
        }

        @Override
        public android.os.ParcelFileDescriptor openFile(Uri uri, String mode)
                throws java.io.FileNotFoundException {
            java.io.File file = fileOf(uri);
            if (file == null || !"r".equals(mode)) {
                throw new java.io.FileNotFoundException();
            }
            return android.os.ParcelFileDescriptor.open(
                file, android.os.ParcelFileDescriptor.MODE_READ_ONLY);
        }

        @Override
        public String getType(Uri uri) {
            return fileOf(uri) == null ? null : sType;
        }

        @Override
        public android.database.Cursor query(Uri uri, String[] projection, String selection,
                String[] args, String order) {
            java.io.File file = fileOf(uri);
            if (file == null) {
                return null;
            }
            String[] columns = projection != null ? projection : new String[] {
                android.provider.OpenableColumns.DISPLAY_NAME, android.provider.OpenableColumns.SIZE};
            Object[] row = new Object[columns.length];
            for (int i = 0; i < columns.length; i++) {
                if (android.provider.OpenableColumns.DISPLAY_NAME.equals(columns[i])) {
                    row[i] = file.getName();
                } else if (android.provider.OpenableColumns.SIZE.equals(columns[i])) {
                    row[i] = file.length();
                }
            }
            android.database.MatrixCursor cursor = new android.database.MatrixCursor(columns, 1);
            cursor.addRow(row);
            return cursor;
        }

        @Override
        public Uri insert(Uri uri, android.content.ContentValues values) {
            return null;
        }

        @Override
        public int update(Uri uri, android.content.ContentValues values, String where, String[] args) {
            return 0;
        }

        @Override
        public int delete(Uri uri, String where, String[] args) {
            return 0;
        }
    }
