package com.trainsync.app;

import android.Manifest;
import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioPlaybackCaptureConfiguration;
import android.media.AudioRecord;
import android.media.AudioTrack;
import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.projection.MediaProjection;
import android.media.projection.MediaProjectionManager;
import android.net.Uri;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.os.SystemClock;
import android.util.Log;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Foreground service handling audio capture (MediaProjection), local file decoding + playback,
 * and 440 Hz sync test-tone generation, pushing 48 kHz stereo PCM16 10 ms frames to NativeBridge.
 */
public class AudioShareService extends Service {

    private static final String TAG = "TrainSyncService";

    public static final String ACTION_START_CAPTURE = "com.trainsync.app.ACTION_START_CAPTURE";
    public static final String ACTION_START_FILE = "com.trainsync.app.ACTION_START_FILE";
    public static final String ACTION_START_TONE = "com.trainsync.app.ACTION_START_TONE";
    public static final String ACTION_STOP = "com.trainsync.app.ACTION_STOP";
    public static final String ACTION_STATE_CHANGED = "com.trainsync.app.ACTION_STATE_CHANGED";

    public static final String EXTRA_RESULT_CODE = "result_code";
    public static final String EXTRA_RESULT_DATA = "result_data";
    public static final String EXTRA_FILE_URI = "file_uri";

    public static final int MODE_IDLE = 0;
    public static final int MODE_CAPTURE = 1;
    public static final int MODE_FILE = 2;
    public static final int MODE_TONE = 3;

    public static final int SAMPLE_RATE = 48000;
    public static final int CHANNELS = 2;
    public static final int FRAME_SAMPLES = 480; // 10 ms at 48 kHz
    public static final int FRAME_BYTES = FRAME_SAMPLES * CHANNELS * 2; // 1920 bytes

    private static final String CHANNEL_ID = "trainsync_stream";
    private static final int NOTIF_ID = 1001;

    private static volatile boolean running = false;
    private static volatile int currentMode = MODE_IDLE;
    private static volatile String statusMessage = "Ready";

    private volatile AtomicBoolean workerActive = new AtomicBoolean(false);
    private volatile String pendingError = null;
    private Thread workerThread;
    private MediaProjection mediaProjection;
    private MediaProjection.Callback projectionCallback;
    private PowerManager.WakeLock wakeLock;
    private WifiManager.WifiLock wifiLock;
    private Handler mainHandler;

    public static boolean isRunning() {
        return running;
    }

    public static int getCurrentMode() {
        return currentMode;
    }

    public static String getStatusMessage() {
        return statusMessage;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        mainHandler = new Handler(Looper.getMainLooper());
        createNotificationChannel();
        acquireLocks();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent == null || intent.getAction() == null) {
            stopEverythingAndSelf();
            return START_NOT_STICKY;
        }

        String action = intent.getAction();
        if (ACTION_STOP.equals(action)) {
            // Notification Stop ends the room, not just the current audio source.
            // Close listener sockets before broadcasting inactive state.
            try {
                NativeBridge.stopServer();
            } catch (Throwable t) {
                Log.w(TAG, "Could not stop room server", t);
            }
            stopEverythingAndSelf();
            return START_NOT_STICKY;
        }

        stopWorker();
        pendingError = null;

        try {
            if (ACTION_START_CAPTURE.equals(action)) {
                int resultCode = intent.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED);
                Intent resultData = getParcelableIntentExtra(intent, EXTRA_RESULT_DATA);
                startCaptureMode(resultCode, resultData);
            } else if (ACTION_START_FILE.equals(action)) {
                String uriStr = intent.getStringExtra(EXTRA_FILE_URI);
                Uri fileUri = uriStr != null ? Uri.parse(uriStr) : null;
                startFileMode(fileUri);
            } else if (ACTION_START_TONE.equals(action)) {
                startToneMode();
            } else {
                stopEverythingAndSelf();
            }
        } catch (SecurityException | IllegalStateException e) {
            // Consent may be withdrawn between Activity result and service start.
            Log.w(TAG, "Could not start audio foreground service", e);
            pendingError = "Sharing could not start: permission or audio service unavailable";
            stopEverythingAndSelf();
        }

        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public void onDestroy() {
        stopWorker();
        releaseProjection();
        releaseLocks();
        // Do not replace a terminal failure message emitted before stopSelf().
        if (running) updateState(false, MODE_IDLE, "Stopped");
        super.onDestroy();
    }

    @SuppressWarnings("deprecation")
    private static Intent getParcelableIntentExtra(Intent intent, String key) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            return intent.getParcelableExtra(key, Intent.class);
        }
        return intent.getParcelableExtra(key);
    }

    private void startCaptureMode(int resultCode, Intent resultData) {
        // Android 14 requires startForeground with MEDIA_PROJECTION type BEFORE getMediaProjection().
        Notification notif = buildNotification("Sharing movie / app audio");
        startForegroundTyped(notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION);

        if (resultCode != Activity.RESULT_OK || resultData == null) {
            updateState(false, MODE_IDLE, "Screen/audio capture permission denied");
            stopSelf();
            return;
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            updateState(false, MODE_IDLE, "RECORD_AUDIO permission missing");
            stopSelf();
            return;
        }

        MediaProjectionManager mpm = (MediaProjectionManager) getSystemService(Context.MEDIA_PROJECTION_SERVICE);
        if (mpm == null) {
            updateState(false, MODE_IDLE, "MediaProjection unavailable");
            stopSelf();
            return;
        }

        mediaProjection = mpm.getMediaProjection(resultCode, resultData);
        if (mediaProjection == null) {
            updateState(false, MODE_IDLE, "Could not start MediaProjection");
            stopSelf();
            return;
        }

        final MediaProjection activeProjection = mediaProjection;
        projectionCallback = new MediaProjection.Callback() {
            @Override
            public void onStop() {
                Log.i(TAG, "MediaProjection stopped by system");
                if (mediaProjection == activeProjection) stopEverythingAndSelf();
            }
        };
        mediaProjection.registerCallback(projectionCallback, mainHandler);

        updateState(true, MODE_CAPTURE, "Streaming App Audio");
        startWorker("TrainSync-Capture", new WorkerTask() {
            @Override public void run(AtomicBoolean active) {
                runCaptureLoop(activeProjection, active);
            }
        });
    }

    private void startFileMode(final Uri fileUri) {
        Notification notif = buildNotification("Streaming local media file");
        startForegroundTyped(notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);

        if (fileUri == null) {
            updateState(false, MODE_IDLE, "No media file selected");
            stopSelf();
            return;
        }

        updateState(true, MODE_FILE, "Streaming Local File");
        startWorker("TrainSync-File", new WorkerTask() {
            @Override public void run(AtomicBoolean active) {
                runFileLoop(fileUri, active);
            }
        });
    }

    private void startToneMode() {
        Notification notif = buildNotification("Streaming 440 Hz test tone");
        startForegroundTyped(notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);

        updateState(true, MODE_TONE, "Streaming 440 Hz Test Tone");
        startWorker("TrainSync-Tone", new WorkerTask() {
            @Override public void run(AtomicBoolean active) {
                runToneLoop(active);
            }
        });
    }

    private void startForegroundTyped(Notification notif, int fgsType) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIF_ID, notif, fgsType);
        } else {
            startForeground(NOTIF_ID, notif);
        }
    }

    private interface WorkerTask {
        void run(AtomicBoolean active);
    }

    private void startWorker(String name, final WorkerTask task) {
        final AtomicBoolean active = new AtomicBoolean(true);
        workerActive = active;
        workerThread = new Thread(new Runnable() {
            @Override
            public void run() {
                try {
                    task.run(active);
                } catch (Throwable t) {
                    Log.e(TAG, "Worker error in " + name, t);
                    if (workerActive == active) pendingError = "Audio worker failed: " + t.getClass().getSimpleName();
                } finally {
                    if (active.compareAndSet(true, false)) {
                        mainHandler.post(new Runnable() {
                            @Override
                            public void run() {
                                if (workerActive == active) stopEverythingAndSelf();
                            }
                        });
                    }
                }
            }
        }, name);
        workerThread.start();
    }

    private void stopWorker() {
        workerActive.set(false);
        workerActive = new AtomicBoolean(false); // invalidate queued old completion callbacks
        releaseProjection(); // unblock capture before waiting
        Thread t = workerThread;
        workerThread = null;
        if (t != null) {
            t.interrupt();
            try {
                t.join(1000);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
        }
    }

    private void stopEverythingAndSelf() {
        stopWorker();
        String msg = pendingError != null ? pendingError : "Stopped";
        pendingError = null;
        updateState(false, MODE_IDLE, msg);
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    private void releaseProjection() {
        MediaProjection mp = mediaProjection;
        mediaProjection = null;
        if (mp != null) {
            if (projectionCallback != null) {
                try {
                    mp.unregisterCallback(projectionCallback);
                } catch (Throwable ignored) {
                }
                projectionCallback = null;
            }
            try {
                mp.stop();
            } catch (Throwable ignored) {
            }
        }
    }

    private void runCaptureLoop(MediaProjection projection, AtomicBoolean active) {
        AudioRecord recorder = null;
        try {
            AudioPlaybackCaptureConfiguration config =
                    new AudioPlaybackCaptureConfiguration.Builder(projection)
                            .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                            .addMatchingUsage(AudioAttributes.USAGE_GAME)
                            .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                            .build();

            AudioFormat format = new AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(SAMPLE_RATE)
                    .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                    .build();

            int minBuf = AudioRecord.getMinBufferSize(
                    SAMPLE_RATE, AudioFormat.CHANNEL_IN_STEREO, AudioFormat.ENCODING_PCM_16BIT);
            int bufSize = Math.max(minBuf, FRAME_BYTES * 6);

            recorder = new AudioRecord.Builder()
                    .setAudioFormat(format)
                    .setBufferSizeInBytes(bufSize)
                    .setAudioPlaybackCaptureConfig(config)
                    .build();

            if (recorder.getState() != AudioRecord.STATE_INITIALIZED) {
                Log.e(TAG, "AudioRecord failed to initialize");
                if (workerActive == active) pendingError = "Capture init failed";
                return;
            }

            recorder.startRecording();
            byte[] frame = new byte[FRAME_BYTES];
            int offset = 0;
            // Anchor monotonic clock to wall clock so cellular NTP adjustments never jump hostTsMs.
            final long baseEpochMs = System.currentTimeMillis();
            final long baseElapsedMs = SystemClock.elapsedRealtime();

            while (active.get()) {
                int read = recorder.read(frame, offset, FRAME_BYTES - offset, AudioRecord.READ_NON_BLOCKING);
                if (read > 0) {
                    offset += read;
                    if (offset == FRAME_BYTES && active.get()) {
                        long monoMs = baseEpochMs + (SystemClock.elapsedRealtime() - baseElapsedMs);
                        NativeBridge.pushAudioFrame(frame, FRAME_BYTES, monoMs);
                        offset = 0;
                    }
                } else if (read < 0) {
                    Log.w(TAG, "AudioRecord read error: " + read);
                    if (workerActive == active) pendingError = "Audio capture ended (read error " + read + ")";
                    break;
                } else {
                    sleepUntilNs(System.nanoTime() + 2_000_000L);
                }
            }
        } catch (SecurityException se) {
            Log.e(TAG, "Capture permission error", se);
            if (workerActive == active) pendingError = "Capture permission error";
        } finally {
            if (recorder != null) {
                try {
                    if (recorder.getRecordingState() == AudioRecord.RECORDSTATE_RECORDING) {
                        recorder.stop();
                    }
                } catch (Throwable ignored) {
                }
                try {
                    recorder.release();
                } catch (Throwable ignored) {
                }
            }
        }
    }

    private void runToneLoop(AtomicBoolean active) {
        AudioTrack track = createOutputAudioTrack();
        if (track != null) {
            try {
                // Pre-pad 60ms of silence on host AudioTrack so host & friend Hotspot buffer align.
                byte[] silence = new byte[FRAME_BYTES * 6];
                track.write(silence, 0, silence.length, AudioTrack.WRITE_NON_BLOCKING);
                track.play();
            } catch (Throwable t) {
                Log.w(TAG, "Host AudioTrack play failed for tone", t);
                track.release();
                track = null;
            }
        }

        byte[] frame = new byte[FRAME_BYTES];
        ByteBuffer bb = ByteBuffer.wrap(frame).order(ByteOrder.LITTLE_ENDIAN);
        final double freq = 440.0;
        final double twoPiFreq = 2.0 * Math.PI * freq;
        long sampleIndex = 0;
        long nextTickNs = System.nanoTime();
        final long baseEpochMs = System.currentTimeMillis();
        final long baseElapsedMs = SystemClock.elapsedRealtime();

        try {
            while (active.get()) {
                bb.clear();
                for (int i = 0; i < FRAME_SAMPLES; i++) {
                    // Smooth 250 ms chime pulse every 1000 ms for easy sync checking.
                    long posInSec = sampleIndex % SAMPLE_RATE;
                    double env = 0.0;
                    int pulseSamples = SAMPLE_RATE / 4; // 250 ms
                    if (posInSec < pulseSamples) {
                        double phase = (double) posInSec / pulseSamples;
                        env = 0.5 * (1.0 - Math.cos(2.0 * Math.PI * phase));
                    }
                    double t = (double) sampleIndex / SAMPLE_RATE;
                    short s = (short) Math.round(Math.sin(twoPiFreq * t) * env * 0.25 * 32767.0);
                    bb.putShort(s);
                    bb.putShort(s);
                    sampleIndex++;
                }

                if (!active.get()) break;
                long monoMs = baseEpochMs + (SystemClock.elapsedRealtime() - baseElapsedMs);
                NativeBridge.pushAudioFrame(frame, FRAME_BYTES, monoMs);
                if (track != null) {
                    writeHostPcm(track, frame, active);
                }

                nextTickNs += 10_000_000L;
                if (System.nanoTime() - nextTickNs > 100_000_000L) nextTickNs = System.nanoTime();
                sleepUntilNs(nextTickNs);
            }
        } finally {
            releaseAudioTrack(track);
        }
    }

    private void runFileLoop(Uri fileUri, AtomicBoolean active) {
        MediaExtractor extractor = new MediaExtractor();
        MediaCodec codec = null;
        AudioTrack track = null;

        try {
            extractor.setDataSource(this, fileUri, null);
            int audioTrackIndex = -1;
            MediaFormat inputFormat = null;
            String mime = null;

            for (int i = 0; i < extractor.getTrackCount(); i++) {
                MediaFormat fmt = extractor.getTrackFormat(i);
                String m = fmt.getString(MediaFormat.KEY_MIME);
                if (m != null && m.startsWith("audio/")) {
                    audioTrackIndex = i;
                    inputFormat = fmt;
                    mime = m;
                    break;
                }
            }

            if (audioTrackIndex < 0 || inputFormat == null || mime == null) {
                Log.w(TAG, "No audio track found in URI: " + fileUri);
                if (workerActive == active) pendingError = "No audio track in file";
                return;
            }

            extractor.selectTrack(audioTrackIndex);
            int srcRate = inputFormat.containsKey(MediaFormat.KEY_SAMPLE_RATE)
                    ? inputFormat.getInteger(MediaFormat.KEY_SAMPLE_RATE) : SAMPLE_RATE;
            int srcChannels = inputFormat.containsKey(MediaFormat.KEY_CHANNEL_COUNT)
                    ? inputFormat.getInteger(MediaFormat.KEY_CHANNEL_COUNT) : CHANNELS;
            int srcEncoding = inputFormat.containsKey(MediaFormat.KEY_PCM_ENCODING)
                    ? inputFormat.getInteger(MediaFormat.KEY_PCM_ENCODING) : AudioFormat.ENCODING_PCM_16BIT;

            codec = MediaCodec.createDecoderByType(mime);
            codec.configure(inputFormat, null, null, 0);
            codec.start();

            track = createOutputAudioTrack();
            if (track != null) {
                // Pre-pad 60ms of silence on host AudioTrack to match Hotspot jitter buffer.
                byte[] silence = new byte[FRAME_BYTES * 6];
                track.write(silence, 0, silence.length, AudioTrack.WRITE_NON_BLOCKING);
                track.play();
            }

            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            PcmFrameAccumulator accumulator = new PcmFrameAccumulator(track);
            LinearResampler resampler = new LinearResampler(srcRate, srcChannels, srcEncoding);

            boolean inputDone = false;
            boolean outputDone = false;

            while (active.get() && !outputDone) {
                if (!inputDone) {
                    int inIndex = codec.dequeueInputBuffer(10_000);
                    if (inIndex >= 0) {
                        ByteBuffer inBuf = codec.getInputBuffer(inIndex);
                        if (inBuf != null) {
                            int sampleSize = extractor.readSampleData(inBuf, 0);
                            if (sampleSize < 0) {
                                codec.queueInputBuffer(inIndex, 0, 0, 0L, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                                inputDone = true;
                            } else {
                                long ptsUs = extractor.getSampleTime();
                                codec.queueInputBuffer(inIndex, 0, sampleSize, ptsUs, 0);
                                extractor.advance();
                            }
                        }
                    }
                }

                int outIndex = codec.dequeueOutputBuffer(info, 10_000);
                if (outIndex >= 0) {
                    ByteBuffer outBuf = codec.getOutputBuffer(outIndex);
                    if (outBuf != null && info.size > 0) {
                        outBuf.position(info.offset);
                        outBuf.limit(info.offset + info.size);
                        resampler.process(outBuf, info.size, accumulator, active);
                    }
                    codec.releaseOutputBuffer(outIndex, false);
                    if ((info.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
                        outputDone = true;
                    }
                } else if (outIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    MediaFormat outFmt = codec.getOutputFormat();
                    int newRate = outFmt.containsKey(MediaFormat.KEY_SAMPLE_RATE)
                            ? outFmt.getInteger(MediaFormat.KEY_SAMPLE_RATE) : srcRate;
                    int newCh = outFmt.containsKey(MediaFormat.KEY_CHANNEL_COUNT)
                            ? outFmt.getInteger(MediaFormat.KEY_CHANNEL_COUNT) : srcChannels;
                    int newEnc = outFmt.containsKey(MediaFormat.KEY_PCM_ENCODING)
                            ? outFmt.getInteger(MediaFormat.KEY_PCM_ENCODING) : AudioFormat.ENCODING_PCM_16BIT;
                    resampler.reconfigure(newRate, newCh, newEnc);
                }
            }

            if (active.get()) {
                accumulator.flushPad(active);
            }
        } catch (Throwable e) {
            Log.e(TAG, "Error decoding file", e);
            if (workerActive == active) pendingError = "File decode failed: " + e.getClass().getSimpleName();
        } finally {
            if (codec != null) {
                try {
                    codec.stop();
                } catch (Throwable ignored) {
                }
                try {
                    codec.release();
                } catch (Throwable ignored) {
                }
            }
            try {
                extractor.release();
            } catch (Throwable ignored) {
            }
            releaseAudioTrack(track);
        }
    }

    private AudioTrack createOutputAudioTrack() {
        try {
            AudioAttributes attrs = new AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build();
            AudioFormat fmt = new AudioFormat.Builder()
                    .setSampleRate(SAMPLE_RATE)
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                    .build();
            int minBuf = AudioTrack.getMinBufferSize(
                    SAMPLE_RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT);
            int bufSize = Math.max(minBuf, FRAME_BYTES * 24);
            return new AudioTrack(attrs, fmt, bufSize, AudioTrack.MODE_STREAM, 0);
        } catch (Throwable t) {
            Log.w(TAG, "Failed to create AudioTrack", t);
            return null;
        }
    }

    // AudioTrack nonblocking writes may accept only part of a frame. Retry the
    // remainder within the 10ms pacing budget, never stall remote playback indefinitely.
    private static void writeHostPcm(AudioTrack track, byte[] frame, AtomicBoolean active) {
        final long deadlineNs = System.nanoTime() + 6_000_000L;
        int offset = 0;
        while (offset < frame.length && active.get()) {
            int written = track.write(frame, offset, frame.length - offset, AudioTrack.WRITE_NON_BLOCKING);
            if (written < 0) return;
            offset += written;
            if (offset == frame.length || System.nanoTime() >= deadlineNs) return;
            if (written == 0) sleepUntilNs(System.nanoTime() + 1_000_000L);
        }
    }

    private void releaseAudioTrack(AudioTrack track) {
        if (track != null) {
            try {
                if (track.getPlayState() == AudioTrack.PLAYSTATE_PLAYING) {
                    track.stop();
                }
            } catch (Throwable ignored) {
            }
            try {
                track.release();
            } catch (Throwable ignored) {
            }
        }
    }

    private static void sleepUntilNs(long targetNs) {
        long now = System.nanoTime();
        long diffNs = targetNs - now;
        if (diffNs <= 0L) {
            return;
        }
        try {
            long ms = diffNs / 1_000_000L;
            int ns = (int) (diffNs % 1_000_000L);
            Thread.sleep(ms, ns);
        } catch (InterruptedException ignored) {
            Thread.currentThread().interrupt();
        }
    }

    /**
     * Collects stereo 48 kHz PCM16 samples into exact 10 ms (1920-byte) frames,
     * pacing output against wall-clock time so local AudioTrack and remote listeners stay synced.
     */
    private static final class PcmFrameAccumulator {
        private final AudioTrack hostTrack;
        private final byte[] frame = new byte[FRAME_BYTES];
        private final ByteBuffer bb = ByteBuffer.wrap(frame).order(ByteOrder.LITTLE_ENDIAN);
        private int sampleCount = 0;
        private long nextTickNs = 0L;
        private final long baseEpochMs = System.currentTimeMillis();
        private final long baseElapsedMs = SystemClock.elapsedRealtime();

        PcmFrameAccumulator(AudioTrack hostTrack) {
            this.hostTrack = hostTrack;
        }

        void pushStereoSample(short left, short right, AtomicBoolean active) {
            bb.putShort(left);
            bb.putShort(right);
            sampleCount++;
            if (sampleCount == FRAME_SAMPLES) {
                emitFrame(active);
            }
        }

        void flushPad(AtomicBoolean active) {
            if (sampleCount > 0 && active.get()) {
                while (sampleCount < FRAME_SAMPLES) {
                    bb.putShort((short) 0);
                    bb.putShort((short) 0);
                    sampleCount++;
                }
                emitFrame(active);
            }
        }

        private void emitFrame(AtomicBoolean active) {
            if (!active.get()) {
                bb.clear();
                sampleCount = 0;
                return;
            }
            long now = System.nanoTime();
            if (nextTickNs == 0L) {
                nextTickNs = now;
            } else {
                // Prevent runaway drift if codec stalled.
                if (now - nextTickNs > 100_000_000L) {
                    nextTickNs = now;
                }
                sleepUntilNs(nextTickNs);
            }
            nextTickNs += 10_000_000L;
            if (!active.get()) {
                bb.clear();
                sampleCount = 0;
                return;
            }

            long monoMs = baseEpochMs + (SystemClock.elapsedRealtime() - baseElapsedMs);
            NativeBridge.pushAudioFrame(frame, FRAME_BYTES, monoMs);
            if (hostTrack != null) {
                writeHostPcm(hostTrack, frame, active);
            }
            bb.clear();
            sampleCount = 0;
        }
    }

    /**
     * Converts decoded PCM (8/16/float, 1..N channels, any sample rate) to 48 kHz stereo PCM16.
     */
    private static final class LinearResampler {
        private int srcRate;
        private int srcChannels;
        private int srcEncoding;
        private double phase = 0.0;
        private short prevL = 0;
        private short prevR = 0;
        private boolean hasPrev = false;

        LinearResampler(int srcRate, int srcChannels, int srcEncoding) {
            reconfigure(srcRate, srcChannels, srcEncoding);
        }

        void reconfigure(int rate, int channels, int encoding) {
            this.srcRate = Math.max(8000, rate);
            this.srcChannels = Math.max(1, channels);
            this.srcEncoding = encoding;
        }

        void process(ByteBuffer buf, int byteCount, PcmFrameAccumulator out, AtomicBoolean active) {
            buf.order(ByteOrder.LITTLE_ENDIAN);
            int bytesPerSample = bytesPerChannelSample(srcEncoding);
            int frameBytes = bytesPerSample * srcChannels;
            if (frameBytes <= 0) {
                return;
            }
            int numSrcFrames = byteCount / frameBytes;
            if (numSrcFrames <= 0) {
                return;
            }

            double step = (double) srcRate / (double) SAMPLE_RATE;

            for (int i = 0; i < numSrcFrames && active.get(); i++) {
                short curL = readSampleAsPcm16(buf, srcEncoding);
                short curR = srcChannels >= 2 ? readSampleAsPcm16(buf, srcEncoding) : curL;
                for (int c = 2; c < srcChannels; c++) {
                    skipSample(buf, srcEncoding);
                }

                if (srcRate == SAMPLE_RATE) {
                    out.pushStereoSample(curL, curR, active);
                    prevL = curL;
                    prevR = curR;
                    hasPrev = true;
                    continue;
                }

                if (!hasPrev) {
                    prevL = curL;
                    prevR = curR;
                    hasPrev = true;
                }

                while (phase < 1.0 && active.get()) {
                    double frac = phase;
                    short interpL = (short) Math.round(prevL + (curL - prevL) * frac);
                    short interpR = (short) Math.round(prevR + (curR - prevR) * frac);
                    out.pushStereoSample(interpL, interpR, active);
                    phase += step;
                }
                phase -= 1.0;
                prevL = curL;
                prevR = curR;
            }
        }

        private static int bytesPerChannelSample(int encoding) {
            if (encoding == AudioFormat.ENCODING_PCM_FLOAT) {
                return 4;
            }
            if (encoding == AudioFormat.ENCODING_PCM_8BIT) {
                return 1;
            }
            return 2;
        }

        private static short readSampleAsPcm16(ByteBuffer buf, int encoding) {
            if (encoding == AudioFormat.ENCODING_PCM_FLOAT) {
                float f = Math.max(-1.0f, Math.min(1.0f, buf.getFloat()));
                return (short) Math.round(f * 32767.0f);
            }
            if (encoding == AudioFormat.ENCODING_PCM_8BIT) {
                int unsigned = buf.get() & 0xFF;
                return (short) ((unsigned - 128) << 8);
            }
            return buf.getShort();
        }

        private static void skipSample(ByteBuffer buf, int encoding) {
            if (encoding == AudioFormat.ENCODING_PCM_FLOAT) {
                buf.getFloat();
            } else if (encoding == AudioFormat.ENCODING_PCM_8BIT) {
                buf.get();
            } else {
                buf.getShort();
            }
        }
    }

    private void updateState(boolean isActive, int mode, String message) {
        running = isActive;
        currentMode = mode;
        statusMessage = message;
        Intent broadcast = new Intent(ACTION_STATE_CHANGED);
        broadcast.setPackage(getPackageName());
        sendBroadcast(broadcast);
    }

    private void createNotificationChannel() {
        NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm != null && nm.getNotificationChannel(CHANNEL_ID) == null) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID,
                    getString(R.string.notif_channel_name),
                    NotificationManager.IMPORTANCE_LOW);
            ch.setShowBadge(false);
            nm.createNotificationChannel(ch);
        }
    }

    private Notification buildNotification(String text) {
        Intent openApp = new Intent(this, MainActivity.class);
        openApp.setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        PendingIntent contentIntent = PendingIntent.getActivity(
                this, 0, openApp, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);

        Intent stopIntent = new Intent(this, AudioShareService.class);
        stopIntent.setAction(ACTION_STOP);
        PendingIntent stopPi = PendingIntent.getService(
                this, 1, stopIntent, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);

        return new Notification.Builder(this, CHANNEL_ID)
                .setSmallIcon(android.R.drawable.ic_lock_silent_mode_off)
                .setContentTitle(getString(R.string.notif_title))
                .setContentText(text)
                .setOngoing(true)
                .setContentIntent(contentIntent)
                .addAction(new Notification.Action.Builder(
                        null, getString(R.string.btn_stop_sharing), stopPi).build())
                .build();
    }

    private void acquireLocks() {
        try {
            PowerManager pm = (PowerManager) getSystemService(Context.POWER_SERVICE);
            if (pm != null && wakeLock == null) {
                wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "TrainSync::AudioWakeLock");
                wakeLock.setReferenceCounted(false);
                wakeLock.acquire();
            }
        } catch (Throwable t) {
            Log.w(TAG, "Failed to acquire WakeLock", t);
        }

        try {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm != null && wifiLock == null) {
                wifiLock = wm.createWifiLock(
                        WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "TrainSync::WifiLock");
                wifiLock.setReferenceCounted(false);
                wifiLock.acquire();
            }
        } catch (Throwable t) {
            Log.w(TAG, "Failed to acquire WifiLock", t);
        }
    }

    private void releaseLocks() {
        if (wakeLock != null) {
            try {
                if (wakeLock.isHeld()) {
                    wakeLock.release();
                }
            } catch (Throwable ignored) {
            }
            wakeLock = null;
        }
        if (wifiLock != null) {
            try {
                if (wifiLock.isHeld()) {
                    wifiLock.release();
                }
            } catch (Throwable ignored) {
            }
            wifiLock = null;
        }
    }
}
