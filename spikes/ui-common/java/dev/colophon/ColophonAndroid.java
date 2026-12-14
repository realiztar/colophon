package dev.colophon;

import android.app.Activity;
import android.app.Application;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Intent;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.OpenableColumns;
import android.util.Log;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicLong;

/**
 * What the app asks of Android beyond Slint: books in and out through the system's file picker,
 * books it was opened with, sharing, and the reader's screen controls. The app's activity is a
 * NativeActivity with no Java code of its own, so src/android_bridge.rs loads this class from memory.
 *
 * Rust calls the public methods from its own thread; what needs the UI thread runs there. Results go
 * back through the native methods, from any thread.
 */
public final class ColophonAndroid implements Application.ActivityLifecycleCallbacks {
    private static final String TAG = "colophon";
    /** Where an activity saves its fragments' state (Activity.FRAGMENTS_TAG). */
    private static final String FRAGMENTS_STATE = "android:fragments";
    /** The folder under the cache for books brought in. */
    private static final String IMPORT_DIR = "import";

    @SuppressWarnings("deprecation")
    private static final int IMMERSIVE_FLAGS = View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
            | View.SYSTEM_UI_FLAG_FULLSCREEN
            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
            | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
            | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
            | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION;
    /** What leaving immersive mode clears: the layout flags stay, as the translucent bars lay out anyway. */
    @SuppressWarnings("deprecation")
    private static final int HIDING_FLAGS = View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
            | View.SYSTEM_UI_FLAG_FULLSCREEN
            | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION;

    private static final AtomicLong sPartNumber = new AtomicLong();

    private final Activity mActivity;
    private boolean mLaunchIntentRead;
    // UI thread only.
    private boolean mImmersive;
    /** The window's own cutout mode while immersive mode replaces it, else -1. */
    private int mCutoutMode = -1;

    public ColophonAndroid(Activity activity) {
        mActivity = activity;
        activity.getApplication().registerActivityLifecycleCallbacks(this);
    }

    // --- Native callbacks (registered by src/android_bridge.rs) ------------------------------------

    /** The copies of the books a pickBooks request brought in; empty if none. */
    private static native void booksPicked(long request, String[] paths);

    /** Whether a saveDocument request wrote its file. */
    private static native void documentSaved(long request, boolean saved);

    /** A safe file name for a book brought in, not one of `taken`. */
    private static native String importName(String displayName, String mimeType, String[] taken);

    // --- Books in --------------------------------------------------------------------------------

    /** Opens the system's file picker for books; their copies go to booksPicked(request, ...). */
    public void pickBooks(final long request, String[] mimeTypes) {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType("*/*");
        intent.putExtra(Intent.EXTRA_MIME_TYPES, mimeTypes);
        intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
        startForResult(intent, (resultCode, data) -> {
            final List<Uri> uris = resultCode == Activity.RESULT_OK ? resultUris(data) : new ArrayList<Uri>();
            if (uris.isEmpty()) {
                callBooksPicked(request, new String[0]);
                return;
            }
            new Thread(() -> callBooksPicked(request, copyAll(uris)), "colophon-import").start();
        });
    }

    /**
     * The books the app was opened with (open with, share), copied to the cache, on the calling
     * thread. Only the first call reads them; a start from the recent apps reads none.
     */
    public String[] openedWith() {
        synchronized (this) {
            if (mLaunchIntentRead) {
                return new String[0];
            }
            mLaunchIntentRead = true;
        }
        Intent intent = mActivity.getIntent();
        if (intent == null || (intent.getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) {
            return new String[0];
        }
        return copyAll(intentUris(intent));
    }

    private static List<Uri> resultUris(Intent data) {
        List<Uri> uris = new ArrayList<>();
        if (data == null) {
            return uris;
        }
        addClipUris(data.getClipData(), uris);
        if (uris.isEmpty() && data.getData() != null) {
            uris.add(data.getData());
        }
        return uris;
    }

    @SuppressWarnings("deprecation")
    private static List<Uri> intentUris(Intent intent) {
        List<Uri> uris = new ArrayList<>();
        String action = intent.getAction();
        try {
            if (Intent.ACTION_VIEW.equals(action)) {
                if (intent.getData() != null) {
                    uris.add(intent.getData());
                }
                return uris;
            } else if (Intent.ACTION_SEND.equals(action)) {
                Uri stream = intent.getParcelableExtra(Intent.EXTRA_STREAM);
                if (stream != null) {
                    uris.add(stream);
                }
            } else if (Intent.ACTION_SEND_MULTIPLE.equals(action)) {
                ArrayList<Uri> streams = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
                if (streams != null) {
                    for (Uri uri : streams) {
                        if (uri != null) {
                            uris.add(uri);
                        }
                    }
                }
            } else {
                return uris;
            }
        } catch (RuntimeException e) {
            // An app that put something else than a Uri in EXTRA_STREAM.
            Log.w(TAG, "Unreadable " + action + " intent", e);
            uris.clear();
        }
        // Android copies EXTRA_STREAM to the clip data, which carries the read permission.
        if (uris.isEmpty()) {
            addClipUris(intent.getClipData(), uris);
        }
        return uris;
    }

    private static void addClipUris(ClipData clip, List<Uri> uris) {
        if (clip == null) {
            return;
        }
        for (int i = 0; i < clip.getItemCount(); i++) {
            Uri uri = clip.getItemAt(i).getUri();
            if (uri != null) {
                uris.add(uri);
            }
        }
    }

    /** Copies each document to cache/import, under its own name; the paths of those copied. */
    private String[] copyAll(List<Uri> uris) {
        File dir = new File(mActivity.getCacheDir(), IMPORT_DIR);
        if (!dir.isDirectory() && !dir.mkdirs()) {
            Log.w(TAG, "Could not create " + dir);
            return new String[0];
        }
        List<String> taken = new ArrayList<>();
        List<String> paths = new ArrayList<>();
        for (Uri uri : uris) {
            String path = copy(uri, dir, taken);
            if (path != null) {
                paths.add(path);
            }
        }
        return paths.toArray(new String[0]);
    }

    private String copy(Uri uri, File dir, List<String> taken) {
        ContentResolver resolver = mActivity.getContentResolver();
        String name;
        try {
            String mimeType = resolver.getType(uri);
            name = importName(displayName(resolver, uri), mimeType == null ? "" : mimeType,
                    taken.toArray(new String[0]));
        } catch (RuntimeException e) {
            Log.w(TAG, "No name for " + uri, e);
            return null;
        }
        taken.add(name);
        File file = new File(dir, name);
        // Written aside and renamed, so a copy is either whole or absent.
        File part = new File(dir, "." + sPartNumber.incrementAndGet() + ".part");
        try (InputStream in = resolver.openInputStream(uri); OutputStream out = new FileOutputStream(part)) {
            if (in == null) {
                throw new IOException("no content");
            }
            byte[] buffer = new byte[64 * 1024];
            int read;
            while ((read = in.read(buffer)) != -1) {
                out.write(buffer, 0, read);
            }
        } catch (IOException | RuntimeException e) {
            // RuntimeException: SecurityException without a read permission, among others.
            Log.w(TAG, "Could not copy " + uri, e);
            part.delete();
            return null;
        }
        if (!part.renameTo(file)) {
            Log.w(TAG, "Could not rename " + part + " to " + file);
            part.delete();
            return null;
        }
        return file.getAbsolutePath();
    }

    /** The document's name as its provider shows it, else the last part of its URI. */
    private static String displayName(ContentResolver resolver, Uri uri) {
        if (ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            try (Cursor cursor = resolver.query(uri, new String[] { OpenableColumns.DISPLAY_NAME }, null, null,
                    null)) {
                if (cursor != null && cursor.moveToFirst() && !cursor.isNull(0)) {
                    return cursor.getString(0);
                }
            } catch (RuntimeException e) {
                Log.w(TAG, "No display name for " + uri, e);
            }
        }
        String last = uri.getLastPathSegment();
        return last == null ? "" : last;
    }

    private static void callBooksPicked(long request, String[] paths) {
        try {
            booksPicked(request, paths);
        } catch (RuntimeException e) {
            Log.e(TAG, "booksPicked", e);
        }
    }

    // --- Files out -------------------------------------------------------------------------------

    /** Asks where to save a document named `name`, writes `bytes` there, then calls documentSaved. */
    public void saveDocument(final long request, String name, String mimeType, final byte[] bytes) {
        Intent intent = new Intent(Intent.ACTION_CREATE_DOCUMENT);
        intent.addCategory(Intent.CATEGORY_OPENABLE);
        intent.setType(mimeType);
        intent.putExtra(Intent.EXTRA_TITLE, name);
        startForResult(intent, (resultCode, data) -> {
            final Uri uri = resultCode == Activity.RESULT_OK && data != null ? data.getData() : null;
            if (uri == null) {
                callDocumentSaved(request, false);
                return;
            }
            new Thread(() -> callDocumentSaved(request, write(uri, bytes)), "colophon-export").start();
        });
    }

    private boolean write(Uri uri, byte[] bytes) {
        ContentResolver resolver = mActivity.getContentResolver();
        OutputStream out;
        try {
            // "wt" truncates a file the user chose to replace; some providers only know "w".
            out = resolver.openOutputStream(uri, "wt");
        } catch (IOException | RuntimeException e) {
            try {
                out = resolver.openOutputStream(uri, "w");
            } catch (IOException | RuntimeException again) {
                Log.w(TAG, "Could not open " + uri, again);
                return false;
            }
        }
        if (out == null) {
            return false;
        }
        try (OutputStream stream = out) {
            stream.write(bytes);
            return true;
        } catch (IOException | RuntimeException e) {
            Log.w(TAG, "Could not write " + uri, e);
            return false;
        }
    }

    private static void callDocumentSaved(long request, boolean saved) {
        try {
            documentSaved(request, saved);
        } catch (RuntimeException e) {
            Log.e(TAG, "documentSaved", e);
        }
    }

    /** Offers `text` to other apps, in the system's share sheet. */
    public void shareText(String title, String text) {
        Intent send = new Intent(Intent.ACTION_SEND);
        send.setType("text/plain");
        send.putExtra(Intent.EXTRA_TEXT, text);
        if (!title.isEmpty()) {
            send.putExtra(Intent.EXTRA_TITLE, title);
            send.putExtra(Intent.EXTRA_SUBJECT, title);
        }
        final Intent chooser = Intent.createChooser(send, title.isEmpty() ? null : title);
        mActivity.runOnUiThread(() -> {
            try {
                mActivity.startActivity(chooser);
            } catch (RuntimeException e) {
                Log.w(TAG, "Could not share", e);
            }
        });
    }

    // --- Screen ----------------------------------------------------------------------------------

    /** The window's brightness, 0 to 1, or BRIGHTNESS_OVERRIDE_NONE (-1) to follow the system. */
    public void setBrightness(final float level) {
        mActivity.runOnUiThread(() -> {
            Window window = mActivity.getWindow();
            WindowManager.LayoutParams params = window.getAttributes();
            params.screenBrightness = level;
            window.setAttributes(params);
        });
    }

    /** An ActivityInfo.SCREEN_ORIENTATION_* value. */
    public void setOrientation(final int orientation) {
        mActivity.runOnUiThread(() -> mActivity.setRequestedOrientation(orientation));
    }

    public void keepScreenOn(final boolean on) {
        mActivity.runOnUiThread(() -> {
            if (on) {
                mActivity.getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            } else {
                mActivity.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            }
        });
    }

    /** Hides the status and navigation bars; a swipe from an edge shows them for a moment. */
    public void setImmersive(final boolean on) {
        mActivity.runOnUiThread(() -> {
            if (mImmersive != on) {
                mImmersive = on;
                applyImmersive();
            }
        });
    }

    // Touches neither the insets listener nor the bars' colors, which are Slint's: the bars'
    // visibility, and the window's cutout mode while they are hidden.
    @SuppressWarnings("deprecation")
    private void applyImmersive() {
        Window window = mActivity.getWindow();
        // Without the bars the default cutout mode keeps the window out of the cutout, leaving a
        // black band; short edges keep it whole (Slint's safe area includes the cutout).
        WindowManager.LayoutParams params = window.getAttributes();
        int shortEdges = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
        if (mImmersive && params.layoutInDisplayCutoutMode != shortEdges) {
            mCutoutMode = params.layoutInDisplayCutoutMode;
            params.layoutInDisplayCutoutMode = shortEdges;
            window.setAttributes(params);
        } else if (!mImmersive && mCutoutMode != -1) {
            params.layoutInDisplayCutoutMode = mCutoutMode;
            mCutoutMode = -1;
            window.setAttributes(params);
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            WindowInsetsController controller = window.getInsetsController();
            if (controller == null) {
                return;
            }
            if (mImmersive) {
                controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                controller.hide(WindowInsets.Type.systemBars());
            } else {
                controller.show(WindowInsets.Type.systemBars());
            }
        } else {
            // Slint's light-bar flags share this field: change only ours.
            View decor = window.getDecorView();
            int flags = decor.getSystemUiVisibility();
            decor.setSystemUiVisibility(mImmersive ? flags | IMMERSIVE_FLAGS : flags & ~HIDING_FLAGS);
        }
    }

    // --- Activity results ------------------------------------------------------------------------

    private interface ResultHandler {
        /** On the UI thread; `data` may be null. */
        void onResult(int resultCode, Intent data);
    }

    /**
     * A fragment with no view that starts one activity for a result and hears it, since
     * NativeActivity does not pass onActivityResult on. It removes itself once the result is in.
     * Public, with a public constructor, as fragments must be; its state is never restored, since
     * onActivitySaveInstanceState drops it.
     */
    @SuppressWarnings("deprecation")
    public static final class ResultFragment extends android.app.Fragment {
        private ResultHandler mHandler;

        public ResultFragment() {
        }

        @Override
        public void onActivityResult(int requestCode, int resultCode, Intent data) {
            ResultHandler handler = mHandler;
            mHandler = null;
            remove();
            if (handler != null) {
                handler.onResult(resultCode, data);
            }
        }

        void remove() {
            android.app.FragmentManager manager = getFragmentManager();
            if (manager != null) {
                manager.beginTransaction().remove(this).commitAllowingStateLoss();
            }
        }
    }

    private static final AtomicLong sFragmentNumber = new AtomicLong();

    @SuppressWarnings("deprecation")
    private void startForResult(final Intent intent, final ResultHandler handler) {
        mActivity.runOnUiThread(() -> {
            ResultFragment fragment = new ResultFragment();
            fragment.mHandler = handler;
            try {
                mActivity.getFragmentManager().beginTransaction()
                        .add(fragment, "colophon-" + sFragmentNumber.incrementAndGet())
                        .commitNowAllowingStateLoss();
                fragment.startActivityForResult(intent, 1);
            } catch (RuntimeException e) {
                // No app for the intent (ActivityNotFoundException), or the activity is going away.
                Log.w(TAG, "Could not start " + intent.getAction(), e);
                fragment.mHandler = null;
                if (fragment.isAdded()) {
                    fragment.remove();
                }
                handler.onResult(Activity.RESULT_CANCELED, null);
            }
        });
    }

    // --- Activity lifecycle ----------------------------------------------------------------------

    @Override
    public void onActivitySaveInstanceState(Activity activity, Bundle outState) {
        // The system could only bring a ResultFragment back with the app's class loader, which
        // does not have this class: after the process ends behind the file picker, it would fail
        // to start. Its request ends with the process anyway.
        if (activity == mActivity) {
            outState.remove(FRAGMENTS_STATE);
        }
    }

    @Override
    public void onActivityResumed(Activity activity) {
        // Back from another app or the picker: hide the bars again if they came back.
        if (activity == mActivity && mImmersive) {
            applyImmersive();
        }
    }

    @Override
    public void onActivityDestroyed(Activity activity) {
        if (activity == mActivity) {
            activity.getApplication().unregisterActivityLifecycleCallbacks(this);
        }
    }

    @Override
    public void onActivityCreated(Activity activity, Bundle savedInstanceState) {
    }

    @Override
    public void onActivityStarted(Activity activity) {
    }

    @Override
    public void onActivityPaused(Activity activity) {
    }

    @Override
    public void onActivityStopped(Activity activity) {
    }
}
