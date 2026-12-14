package dev.colophon;

import android.app.Notification;
import android.app.NotificationManager;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

/**
 * Holds the app in the foreground while a book plays, so that Android lets it play on with the screen
 * off or another app in front, and shows MediaPlayback's notification meanwhile. MediaPlayback starts
 * it when the book starts playing and stops it when the book pauses or stops; it does nothing else.
 *
 * Android creates it by name, with the app's own class loader, so the APK carries it as code
 * (tools/android/build-apk.sh puts this folder's classes in it) and the manifest declares it.
 * Everything here runs on the main thread.
 */
public final class PlaybackService extends Service {
    private static final String TAG = "colophon";
    /** The playback notification's id. */
    static final int NOTIFICATION_ID = 1;

    /** The notification to show; null to remove it when the service stops. */
    private static Notification sNotification;
    /** The notification it was started with: startForeground needs one, however it ends. */
    private static Notification sStarting;
    /** Whether it should be in the foreground: false once the book paused or stopped. */
    private static boolean sWanted;
    /** The service, from its start until it is asked to stop. */
    private static PlaybackService sRunning;

    /**
     * Shows `notification` with the service in the foreground, starting it if need be. False if Android
     * refuses: on Android 12 and newer, from the background without one of its exemptions (a media
     * button or the notification's own buttons are some).
     */
    static boolean start(Context context, Notification notification) {
        sNotification = notification;
        sWanted = true;
        if (sRunning != null) {
            return sRunning.foreground();
        }
        sStarting = notification;
        try {
            context.startForegroundService(new Intent(context, PlaybackService.class));
            return true;
        } catch (IllegalStateException | SecurityException e) {
            // ForegroundServiceStartNotAllowedException is an IllegalStateException.
            Log.w(TAG, "Could not play in the foreground", e);
            sWanted = false;
            return false;
        }
    }

    /** Leaves the foreground and stops, keeping `notification` on screen (dismissible); null removes it. */
    static void stop(Context context, Notification notification) {
        sWanted = false;
        sNotification = notification;
        if (sRunning != null) {
            sRunning.finish();
        }
        NotificationManager notifications = context.getSystemService(NotificationManager.class);
        if (notification != null) {
            notifications.notify(NOTIFICATION_ID, notification);
        } else {
            notifications.cancel(NOTIFICATION_ID);
        }
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        sRunning = this;
        // Android requires it of a service started for the foreground, even of one about to stop.
        if (foreground() && !sWanted) {
            finish();
        }
        // Not brought back after the process ends: the book plays only in the app's process.
        return START_NOT_STICKY;
    }

    /** Into the foreground with the latest notification; false, and stopped, if Android refuses. */
    private boolean foreground() {
        Notification notification = sNotification != null ? sNotification : sStarting;
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(NOTIFICATION_ID, notification,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
            } else {
                startForeground(NOTIFICATION_ID, notification);
            }
            return true;
        } catch (IllegalStateException | SecurityException e) {
            Log.w(TAG, "Could not play in the foreground", e);
            sWanted = false;
            finish();
            return false;
        }
    }

    private void finish() {
        sRunning = null;
        stopForeground(sNotification != null ? STOP_FOREGROUND_DETACH : STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public void onDestroy() {
        if (sRunning == this) {
            sRunning = null;
        }
    }
}
