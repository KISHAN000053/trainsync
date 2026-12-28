package com.trainsync.app;

/**
 * JNI bridge to the native Rust TrainSync server, audio ring buffer, and QR generator.
 */
public final class NativeBridge {

    static {
        System.loadLibrary("trainsync");
    }

    private NativeBridge() {
    }

    public static native boolean startServer(int port, String token, int sampleRate, int channels);

    public static native void stopServer();

    public static native boolean isServerRunning();

    public static native String getActiveToken();

    public static native void pushAudioFrame(byte[] pcmBytes, int length, long timestampMs);

    public static native int getConnectedCount();

    public static native String getClientStatsJson();

    public static native byte[] generateQrMatrix(String text);
}
