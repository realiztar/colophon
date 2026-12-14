package dev.colophon;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.drawable.Icon;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;
import java.security.SecureRandom;

/**
 * The media controls of the book playing, colophon-media's Android side: a MediaSession, which the lock
 * screen, quick settings, Bluetooth and headsets use; its media notification; the audio focus, given up
 * with a pause when another app takes it; a pause when the headphones are unplugged; and, while the book
 * plays, PlaybackService in the foreground and a wake lock, so that it plays on with the screen off or
 * another app in front.
 *
 * ColophonAndroid's media methods make and drive it, on the main thread, where everything here runs.
 * What the user asks goes to Rust through ColophonAndroid.mediaAction; Rust answers with the
 * playback, so the state here is always Rust's.
 */
final class MediaPlayback {
    private static final String TAG = "colophon";

    // What the user asks, as src/android_bridge.rs reads it.
    static final int ACTION_PLAY = 0;
    static final int ACTION_PAUSE = 1;
    static final int ACTION_TOGGLE = 2;
    static final int ACTION_NEXT = 3;
    static final int ACTION_PREVIOUS = 4;
    static final int ACTION_SEEK_BY = 5;
    static final int ACTION_SET_POSITION = 6;
    static final int ACTION_STOP = 7;

    // The playback, as src/android_bridge.rs sends it.
    static final int STATE_STOPPED = 0;
    static final int STATE_PAUSED = 1;
    static final int STATE_PLAYING = 2;

    // The texts, in the order src/android_bridge.rs sends them.
    static final int LABEL_CHANNEL = 0;
    static final int LABEL_PLAY = 1;
    static final int LABEL_PAUSE = 2;
    static final int LABEL_PREVIOUS = 3;
    static final int LABEL_NEXT = 4;
    static final int LABEL_BACK = 5;
    static final int LABEL_FORWARD = 6;

    private static final String CHANNEL = "playback";
    /** The notification's buttons and its dismissal, broadcast to this app alone. */
    private static final String BUTTON = "dev.colophon.media.";
    private static final String PLAY = BUTTON + "PLAY";
    private static final String PAUSE = BUTTON + "PAUSE";
    private static final String PREVIOUS = BUTTON + "PREVIOUS";
    private static final String NEXT = BUTTON + "NEXT";
    private static final String BACK = BUTTON + "BACK";
    private static final String FORWARD = BUTTON + "FORWARD";
    private static final String DISMISSED = BUTTON + "DISMISSED";
    private static final String[] BUTTONS = { PLAY, PAUSE, PREVIOUS, NEXT, BACK, FORWARD, DISMISSED };
    /**
     * An extra with this run's secret: before Android 13 a receiver registered at run time hears
     * other apps too, and this tells the notification's own broadcasts from theirs.
     */
    private static final String TOKEN = BUTTON + "TOKEN";
    /** The largest side of the cover kept, in pixels: the system shrinks it further. */
    private static final int COVER_SIZE = 512;
    private static final int NOTIFICATIONS_REQUEST = 0x434f;

    /** Whether the notification permission was asked for in this run: once is enough. */
    private static boolean sAskedForNotifications;

    // Whether the app holds the audio focus.
    private static final int FOCUS_NONE = 0;
    private static final int FOCUS_HELD = 1;
    /** Another app has it for a while (a call, a navigation prompt), to give it back. */
    private static final int FOCUS_LENT = 2;

    private final Activity mActivity;
    private final Context mContext;
    private final String[] mLabels;
    private final long mSkipMs;
    private final long mToken = new SecureRandom().nextLong();
    private final Handler mMain = new Handler(Looper.getMainLooper());
    private final MediaSession mSession;
    private final AudioManager mAudio;
    private final AudioFocusRequest mFocusRequest;
    private final PowerManager.WakeLock mWakeLock;
    /** Opens the app, from the notification or the system's player; null without a launcher activity. */
    private final PendingIntent mOpenApp;

    private String mTitle = "";
    private String mArtist = "";
    private String mAlbum = "";
    private long mDurationMs = -1;
    private Bitmap mCover;
    private int mState = STATE_STOPPED;
    private long mPositionMs;
    private float mSpeed = 1;
    private int mFocus = FOCUS_NONE;
    /** The book was paused for another app's sound, to play on when it ends. */
    private boolean mPausedForFocus;
    /** The user dismissed the paused notification: not shown again until the book plays. */
    private boolean mDismissed;
    private boolean mHearingNoise;
    private boolean mClosed;

    private final BroadcastReceiver mButtons = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            button(intent);
        }
    };

    private final BroadcastReceiver mNoise = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            // Headphones unplugged, a Bluetooth headset gone: not out loud, then.
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())
                    && mState == STATE_PLAYING) {
                mPausedForFocus = false;
                action(ACTION_PAUSE, 0);
            }
        }
    };

    /** The texts as MediaPlayback.LABEL_* orders them; the back and forward buttons skip `skipMs`. */
    MediaPlayback(Activity activity, String[] labels, long skipMs) {
        mActivity = activity;
        mContext = activity.getApplicationContext();
        mLabels = labels;
        mSkipMs = skipMs;
        mAudio = mContext.getSystemService(AudioManager.class);
        PowerManager power = mContext.getSystemService(PowerManager.class);
        mWakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "colophon:playback");
        mWakeLock.setReferenceCounted(false);

        // Low: no sound, no peeking over the screen. Making it again only renames it.
        NotificationChannel channel = new NotificationChannel(CHANNEL, label(LABEL_CHANNEL),
                NotificationManager.IMPORTANCE_LOW);
        channel.setShowBadge(false);
        mContext.getSystemService(NotificationManager.class).createNotificationChannel(channel);

        Intent launch = mContext.getPackageManager().getLaunchIntentForPackage(mContext.getPackageName());
        mOpenApp = launch == null ? null
                : PendingIntent.getActivity(mContext, 0, launch,
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);

        // Spoken words: paused rather than played lower under another app's sound.
        AudioAttributes attributes = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .build();
        mFocusRequest = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attributes)
                .setWillPauseWhenDucked(true)
                .setOnAudioFocusChangeListener(this::focusChanged, mMain)
                .build();

        mSession = new MediaSession(mContext, "Colophon");
        mSession.setCallback(new Callback(), mMain);
        if (mOpenApp != null) {
            mSession.setSessionActivity(mOpenApp);
        }
        mSession.setPlaybackState(playbackState());

        IntentFilter buttons = new IntentFilter();
        for (String button : BUTTONS) {
            buttons.addAction(button);
        }
        register(mButtons, buttons);
    }

    private String label(int index) {
        return index < mLabels.length && mLabels[index] != null ? mLabels[index] : "";
    }

    // --- From Rust -------------------------------------------------------------------------------

    /** What plays: the chapter's title, the author, the book, and the chapter's length (-1 unknown). */
    void setMetadata(String title, String artist, String album, long durationMs) {
        mTitle = title;
        mArtist = artist;
        mAlbum = album;
        mDurationMs = durationMs;
        mSession.setMetadata(metadata());
        // The seek bar comes and goes with the length.
        mSession.setPlaybackState(playbackState());
        show();
    }

    void setCover(Bitmap cover) {
        mCover = cover;
        mSession.setMetadata(metadata());
        show();
    }

    /** A STATE_*, the position in what the metadata names, and the speed (1 is normal). */
    void setPlayback(int state, long positionMs, float speed) {
        boolean starts = state == STATE_PLAYING && mState != STATE_PLAYING;
        mState = state;
        mPositionMs = Math.max(0, positionMs);
        mSpeed = speed > 0 ? speed : 1;
        if (state == STATE_PLAYING) {
            mPausedForFocus = false;
            mDismissed = false;
            if (!takeFocus()) {
                // A call goes on: not now.
                action(ACTION_PAUSE, 0);
            }
            if (starts) {
                askForNotifications();
            }
            mWakeLock.acquire();
            hearNoise(true);
            mSession.setActive(true);
        } else {
            if (mWakeLock.isHeld()) {
                mWakeLock.release();
            }
            hearNoise(false);
            // Kept while lent, to play on when it comes back.
            if (state == STATE_STOPPED || !mPausedForFocus) {
                giveUpFocus();
            }
        }
        mSession.setPlaybackState(playbackState());
        show();
    }

    /** Takes the controls away. */
    void close() {
        if (mClosed) {
            return;
        }
        mClosed = true;
        mState = STATE_STOPPED;
        PlaybackService.stop(mContext, null);
        if (mWakeLock.isHeld()) {
            mWakeLock.release();
        }
        hearNoise(false);
        giveUpFocus();
        try {
            mContext.unregisterReceiver(mButtons);
        } catch (IllegalArgumentException e) {
            Log.w(TAG, "Media buttons were not registered", e);
        }
        mSession.release();
    }

    /** A JPEG or PNG file's bytes as a bitmap of at most about COVER_SIZE pixels; null if none. */
    static Bitmap decodeCover(byte[] bytes) {
        if (bytes == null || bytes.length == 0) {
            return null;
        }
        BitmapFactory.Options bounds = new BitmapFactory.Options();
        bounds.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(bytes, 0, bytes.length, bounds);
        int side = Math.max(bounds.outWidth, bounds.outHeight);
        if (side <= 0) {
            Log.w(TAG, "Unreadable cover");
            return null;
        }
        BitmapFactory.Options options = new BitmapFactory.Options();
        options.inSampleSize = 1;
        while (side / (options.inSampleSize * 2) >= COVER_SIZE) {
            options.inSampleSize *= 2;
        }
        try {
            return BitmapFactory.decodeByteArray(bytes, 0, bytes.length, options);
        } catch (RuntimeException e) {
            Log.w(TAG, "Unreadable cover", e);
            return null;
        }
    }

    // --- To Rust ---------------------------------------------------------------------------------

    private static void action(int action, double seconds) {
        try {
            ColophonAndroid.mediaAction(action, seconds);
        } catch (RuntimeException e) {
            Log.e(TAG, "mediaAction", e);
        }
    }

    /** Forward (1) or back (-1) by the skip. */
    private void skip(int direction) {
        action(ACTION_SEEK_BY, direction * mSkipMs / 1000.0);
    }

    /** The user's own pause or stop: the book stays paused when the audio focus comes back. */
    private void userPause(int action) {
        mPausedForFocus = false;
        action(action, 0);
    }

    /** The session's buttons: the system's player, the lock screen, Bluetooth, headsets. */
    private final class Callback extends MediaSession.Callback {
        @Override
        public void onPlay() {
            action(ACTION_PLAY, 0);
        }

        @Override
        public void onPause() {
            userPause(ACTION_PAUSE);
        }

        @Override
        public void onStop() {
            userPause(ACTION_STOP);
        }

        @Override
        public void onSkipToNext() {
            action(ACTION_NEXT, 0);
        }

        @Override
        public void onSkipToPrevious() {
            action(ACTION_PREVIOUS, 0);
        }

        @Override
        public void onFastForward() {
            skip(1);
        }

        @Override
        public void onRewind() {
            skip(-1);
        }

        @Override
        public void onSeekTo(long positionMs) {
            action(ACTION_SET_POSITION, Math.max(0, positionMs) / 1000.0);
        }

        @Override
        public void onCustomAction(String action, Bundle extras) {
            if (BACK.equals(action)) {
                skip(-1);
            } else if (FORWARD.equals(action)) {
                skip(1);
            }
        }
    }

    /** The notification's buttons, before Android 13 (from 13 on, the system's come from the session). */
    private void button(Intent intent) {
        if (intent.getLongExtra(TOKEN, 0) != mToken) {
            return;
        }
        String button = intent.getAction();
        if (PLAY.equals(button)) {
            action(ACTION_PLAY, 0);
        } else if (PAUSE.equals(button)) {
            userPause(ACTION_PAUSE);
        } else if (PREVIOUS.equals(button)) {
            action(ACTION_PREVIOUS, 0);
        } else if (NEXT.equals(button)) {
            action(ACTION_NEXT, 0);
        } else if (BACK.equals(button)) {
            skip(-1);
        } else if (FORWARD.equals(button)) {
            skip(1);
        } else if (DISMISSED.equals(button)) {
            // The paused notification swiped away: done listening for now.
            mDismissed = true;
            userPause(ACTION_STOP);
        }
    }

    // --- Audio focus and noise -------------------------------------------------------------------

    /** True if the app has the audio focus now. */
    private boolean takeFocus() {
        if (mFocus == FOCUS_HELD) {
            return true;
        }
        boolean granted = mAudio.requestAudioFocus(mFocusRequest) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        mFocus = granted ? FOCUS_HELD : FOCUS_NONE;
        return granted;
    }

    private void giveUpFocus() {
        if (mFocus != FOCUS_NONE) {
            mAudio.abandonAudioFocusRequest(mFocusRequest);
            mFocus = FOCUS_NONE;
        }
        mPausedForFocus = false;
    }

    private void focusChanged(int change) {
        switch (change) {
            case AudioManager.AUDIOFOCUS_GAIN:
                mFocus = FOCUS_HELD;
                if (mPausedForFocus) {
                    mPausedForFocus = false;
                    action(ACTION_PLAY, 0);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT:
            case AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK:
                // A call, a navigation prompt, a message's sound: pause, and play on after it. Spoken
                // words are paused rather than played lower (setWillPauseWhenDucked).
                mFocus = FOCUS_LENT;
                if (mState == STATE_PLAYING) {
                    mPausedForFocus = true;
                    action(ACTION_PAUSE, 0);
                }
                break;
            case AudioManager.AUDIOFOCUS_LOSS:
                // Another app plays: pause until the user says otherwise.
                mFocus = FOCUS_NONE;
                mPausedForFocus = false;
                if (mState == STATE_PLAYING) {
                    action(ACTION_PAUSE, 0);
                }
                break;
            default:
                break;
        }
    }

    private void hearNoise(boolean on) {
        if (on && !mHearingNoise) {
            register(mNoise, new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY));
            mHearingNoise = true;
        } else if (!on && mHearingNoise) {
            mContext.unregisterReceiver(mNoise);
            mHearingNoise = false;
        }
    }

    /** Hears `filter` from this app and the system only, where Android lets one say so (13 and newer). */
    private void register(BroadcastReceiver receiver, IntentFilter filter) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            mContext.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            mContext.registerReceiver(receiver, filter);
        }
    }

    // --- What the system shows -------------------------------------------------------------------

    /**
     * Asks for the notification permission (Android 13 and newer). Android shows media notifications
     * without it, but not every phone does: asked for once, when a book first plays, with the app in
     * front.
     */
    private void askForNotifications() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || sAskedForNotifications
                || !mActivity.hasWindowFocus()
                || mContext.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                        == PackageManager.PERMISSION_GRANTED) {
            return;
        }
        sAskedForNotifications = true;
        mActivity.requestPermissions(new String[] { Manifest.permission.POST_NOTIFICATIONS },
                NOTIFICATIONS_REQUEST);
    }

    /** The notification for the state, with the service in the foreground while the book plays. */
    private void show() {
        if (mClosed) {
            return;
        }
        if (mState == STATE_PLAYING) {
            Notification notification = notification();
            if (!PlaybackService.start(mContext, notification)) {
                // Without the foreground the notification at least: the book may stop when Android
                // freezes the app.
                mContext.getSystemService(NotificationManager.class)
                        .notify(PlaybackService.NOTIFICATION_ID, notification);
            }
        } else if (mState == STATE_PAUSED && !mDismissed) {
            PlaybackService.stop(mContext, notification());
        } else {
            PlaybackService.stop(mContext, null);
        }
    }

    private MediaMetadata metadata() {
        MediaMetadata.Builder metadata = new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, mTitle);
        if (!mArtist.isEmpty()) {
            metadata.putString(MediaMetadata.METADATA_KEY_ARTIST, mArtist);
        }
        if (!mAlbum.isEmpty()) {
            metadata.putString(MediaMetadata.METADATA_KEY_ALBUM, mAlbum);
        }
        if (mDurationMs > 0) {
            metadata.putLong(MediaMetadata.METADATA_KEY_DURATION, mDurationMs);
        }
        if (mCover != null) {
            metadata.putBitmap(MediaMetadata.METADATA_KEY_ART, mCover);
        }
        return metadata.build();
    }

    private PlaybackState playbackState() {
        long actions = PlaybackState.ACTION_PLAY | PlaybackState.ACTION_PAUSE
                | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_STOP
                | PlaybackState.ACTION_SKIP_TO_NEXT | PlaybackState.ACTION_SKIP_TO_PREVIOUS
                | PlaybackState.ACTION_FAST_FORWARD | PlaybackState.ACTION_REWIND;
        if (mDurationMs > 0) {
            actions |= PlaybackState.ACTION_SEEK_TO;
        }
        int state = mState == STATE_PLAYING ? PlaybackState.STATE_PLAYING
                : mState == STATE_PAUSED ? PlaybackState.STATE_PAUSED : PlaybackState.STATE_STOPPED;
        // The system moves a playing position on by itself, at the speed given.
        return new PlaybackState.Builder()
                .setActions(actions)
                .setState(state, mPositionMs, mState == STATE_PLAYING ? mSpeed : 0,
                        SystemClock.elapsedRealtime())
                // The back and forward buttons, beside the chapters', from Android 13 on.
                .addCustomAction(new PlaybackState.CustomAction.Builder(BACK, label(LABEL_BACK),
                        android.R.drawable.ic_media_rew).build())
                .addCustomAction(new PlaybackState.CustomAction.Builder(FORWARD, label(LABEL_FORWARD),
                        android.R.drawable.ic_media_ff).build())
                .build();
    }

    private Notification notification() {
        boolean playing = mState == STATE_PLAYING;
        Notification.Builder builder = new Notification.Builder(mContext, CHANNEL)
                .setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle(mTitle)
                .setContentText(mAlbum.isEmpty() ? mArtist : mAlbum)
                .setLargeIcon(mCover)
                .setDeleteIntent(broadcast(DISMISSED))
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setCategory(Notification.CATEGORY_TRANSPORT)
                .setShowWhen(false)
                .setOngoing(playing)
                .addAction(button(android.R.drawable.ic_media_previous, LABEL_PREVIOUS, PREVIOUS))
                .addAction(button(android.R.drawable.ic_media_rew, LABEL_BACK, BACK))
                .addAction(playing ? button(android.R.drawable.ic_media_pause, LABEL_PAUSE, PAUSE)
                        : button(android.R.drawable.ic_media_play, LABEL_PLAY, PLAY))
                .addAction(button(android.R.drawable.ic_media_ff, LABEL_FORWARD, FORWARD))
                .addAction(button(android.R.drawable.ic_media_next, LABEL_NEXT, NEXT))
                // Back, play or pause, and forward when folded.
                .setStyle(new Notification.MediaStyle()
                        .setMediaSession(mSession.getSessionToken())
                        .setShowActionsInCompactView(1, 2, 3));
        if (mOpenApp != null) {
            builder.setContentIntent(mOpenApp);
        }
        return builder.build();
    }

    private Notification.Action button(int icon, int label, String action) {
        return new Notification.Action.Builder(Icon.createWithResource(mContext, icon), label(label),
                broadcast(action)).build();
    }

    private PendingIntent broadcast(String action) {
        Intent intent = new Intent(action).setPackage(mContext.getPackageName()).putExtra(TOKEN, mToken);
        return PendingIntent.getBroadcast(mContext, 0, intent,
                PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }
}
