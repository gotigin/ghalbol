
    /**
     * Show one file in another app. `content` is only valid during this call. False when no app
     * can show it.
     */
    public boolean openPrivateFile(String name, java.nio.ByteBuffer content) throws java.io.IOException {
        String ext = name.substring(name.lastIndexOf('.') + 1).toLowerCase(java.util.Locale.ROOT);
        String type = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext);
        if (type == null) {
            type = "application/octet-stream";
        }
        Uri uri = OpenFileProvider.share(this, name, type, content);
        try {
            startActivity(new Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, type)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION));
            return true;
        } catch (android.content.ActivityNotFoundException e) {
            OpenFileProvider.close();
            return false;
        }
    }

    /**
     * Hand a picture and the words that belong to it to an app that the person picks in Android's
     * share menu. `content` is only valid during this call.
     */
    public void sharePicture(String title, String words, String name, java.nio.ByteBuffer content)
            throws java.io.IOException {
        String type = "image/png";
        Uri uri = OpenFileProvider.offer(this, name, type, content);
        Intent send = new Intent(Intent.ACTION_SEND)
            .setType(type)
            .putExtra(Intent.EXTRA_STREAM, uri)
            .putExtra(Intent.EXTRA_TEXT, words)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        // The permission to read the picture, also for the preview in the menu itself.
        send.setClipData(android.content.ClipData.newUri(getContentResolver(), name, uri));
        // This app takes what others share, so it would offer itself.
        startActivity(Intent.createChooser(send, title)
            .putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS,
                new android.content.ComponentName[] {getComponentName()}));
    }

    /** The app the file was opened in can read it no longer. */
    public void closePrivateFile() {
        OpenFileProvider.close();
    }

    /**
     * Lets another app read the file opened last or the pictures shared last, and nothing else. The
     * decrypted bytes are only in memory, never in a file, so nothing is left behind however this
     * app ends. Nested here because cargo-makepad compiles a fixed list of Java files.
     */
    public static final class OpenFileProvider extends android.content.ContentProvider {
        /** Opened: gone when this app is locked. */
        private static Shared sShared;
        /**
         * Shared: given away on purpose, and some apps read it only when the person sends it. So it
         * stays when this app is locked meanwhile, and for a few more shares.
         */
        private static final java.util.ArrayDeque<Shared> sOffered = new java.util.ArrayDeque<>();
        private static final int OFFERED_KEPT = 5;

        private static final class Shared extends android.os.ProxyFileDescriptorCallback {
            final Uri uri;
            final String name;
            final String type;
            final int size;
            private android.os.MemoryFile memory;

            Shared(Uri uri, String name, String type, java.nio.ByteBuffer content)
                    throws java.io.IOException {
                this.uri = uri;
                this.name = name;
                this.type = type;
                size = content.remaining();
                memory = new android.os.MemoryFile(null, Math.max(size, 1));
                byte[] part = new byte[64 * 1024];
                for (int at = 0; at < size; ) {
                    int n = Math.min(part.length, size - at);
                    content.get(part, 0, n);
                    memory.writeBytes(part, 0, at, n);
                    at += n;
                }
            }

            synchronized void close() {
                if (memory != null) {
                    memory.close();
                    memory = null;
                }
            }

            @Override
            public long onGetSize() {
                return size;
            }

            @Override
            public synchronized int onRead(long offset, int wanted, byte[] data)
                    throws android.system.ErrnoException {
                if (memory == null) {
                    throw new android.system.ErrnoException("read", android.system.OsConstants.EIO);
                }
                int n = (int) Math.min(wanted, size - offset);
                if (n <= 0) {
                    return 0;
                }
                try {
                    return memory.readBytes(data, (int) offset, 0, n);
                } catch (java.io.IOException e) {
                    throw new android.system.ErrnoException("read", android.system.OsConstants.EIO);
                }
            }

            @Override
            public void onRelease() {
                // The other app may open the file again.
            }
        }

        static synchronized Uri share(Context context, String name, String type,
                java.nio.ByteBuffer content) throws java.io.IOException {
            close();
            sShared = new Shared(newUri(context, name), name, type, content);
            return sShared.uri;
        }

        static synchronized Uri offer(Context context, String name, String type,
                java.nio.ByteBuffer content) throws java.io.IOException {
            Shared offered = new Shared(newUri(context, name), name, type, content);
            sOffered.addLast(offered);
            if (sOffered.size() > OFFERED_KEPT) {
                sOffered.removeFirst().close();
            }
            return offered.uri;
        }

        /** The random part keeps an earlier permission from reaching a later file. */
        private static Uri newUri(Context context, String name) {
            return new Uri.Builder()
                .scheme("content")
                .authority(context.getPackageName() + ".openfile")
                .appendPath(java.util.UUID.randomUUID().toString())
                .appendPath(name)
                .build();
        }

        static synchronized void close() {
            if (sShared != null) {
                sShared.close();
                sShared = null;
            }
        }

        private static synchronized Shared sharedAt(Uri uri) {
            for (Shared offered : sOffered) {
                if (uri.equals(offered.uri)) {
                    return offered;
                }
            }
            return sShared != null && uri.equals(sShared.uri) ? sShared : null;
        }

        /** Not the main thread: it may be busy drawing while the other app reads. */
        private static final class Reader {
            static final android.os.Handler HANDLER;
            static {
                android.os.HandlerThread thread = new android.os.HandlerThread("open-file");
                thread.start();
                HANDLER = new android.os.Handler(thread.getLooper());
            }
        }

        @Override
        public boolean onCreate() {
            return true;
        }

        @Override
        public android.os.ParcelFileDescriptor openFile(Uri uri, String mode)
                throws java.io.FileNotFoundException {
            Shared shared = sharedAt(uri);
            if (shared == null || !"r".equals(mode)) {
                throw new java.io.FileNotFoundException();
            }
            try {
                return getContext().getSystemService(android.os.storage.StorageManager.class)
                    .openProxyFileDescriptor(
                        android.os.ParcelFileDescriptor.MODE_READ_ONLY, shared, Reader.HANDLER);
            } catch (java.io.IOException e) {
                throw new java.io.FileNotFoundException(e.getMessage());
            }
        }

        @Override
        public String getType(Uri uri) {
            Shared shared = sharedAt(uri);
            return shared == null ? null : shared.type;
        }

        @Override
        public android.database.Cursor query(Uri uri, String[] projection, String selection,
                String[] args, String order) {
            Shared shared = sharedAt(uri);
            if (shared == null) {
                return null;
            }
            String[] columns = projection != null ? projection : new String[] {
                android.provider.OpenableColumns.DISPLAY_NAME, android.provider.OpenableColumns.SIZE};
            Object[] row = new Object[columns.length];
            for (int i = 0; i < columns.length; i++) {
                if (android.provider.OpenableColumns.DISPLAY_NAME.equals(columns[i])) {
                    row[i] = shared.name;
                } else if (android.provider.OpenableColumns.SIZE.equals(columns[i])) {
                    row[i] = (long) shared.size;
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
