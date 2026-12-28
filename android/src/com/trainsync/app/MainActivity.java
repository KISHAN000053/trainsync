package com.trainsync.app;

import android.Manifest;
import android.app.Activity;
import android.content.BroadcastReceiver;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.media.projection.MediaProjectionManager;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.View;
import android.widget.Button;
import android.widget.ImageView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.security.SecureRandom;
import java.util.Collections;
import java.util.Enumeration;

/**
 * Main host control UI for TrainSync: displays hotspot link & QR code,
 * live listener count, and audio sharing mode controls.
 */
public class MainActivity extends Activity {

    private static final String TAG = "TrainSyncMain";
    private static final int SERVER_PORT = 8765;
    private static final int SAMPLE_RATE = 48000;
    private static final int CHANNELS = 2;

    private static final int REQ_PERMISSIONS = 100;
    private static final int REQ_CAPTURE = 101;
    private static final int REQ_OPEN_FILE = 102;

    private static final String KEY_TOKEN = "room_token";
    private static final String KEY_EXPLICIT_STOP = "explicit_stop";
    private static final String TOKEN_CHARS = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

    private TextView tvStatus;
    private View viewStatusDot;
    private TextView tvListenerCount;
    private TextView tvClientStats;
    private TextView tvShareUrl;
    private TextView tvIpNote;
    private ImageView ivQrCode;
    private Button btnShareMovie;
    private Button btnShareFile;
    private Button btnTestTone;
    private Button btnStopSharing;

    private String roomToken;
    private String currentShareUrl = "";
    private String lastQrUrl = "";
    private boolean serverRunning = false;
    private boolean explicitlyStopped = false;
    private boolean pendingCaptureAfterPerm = false;

    private final Handler pollHandler = new Handler(Looper.getMainLooper());
    private final Runnable pollRunnable = new Runnable() {
        @Override
        public void run() {
            refreshStatsAndUi();
            pollHandler.postDelayed(this, 1000L);
        }
    };

    private final BroadcastReceiver stateReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            refreshStatsAndUi();
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.activity_main);

        if (savedInstanceState != null) {
            roomToken = savedInstanceState.getString(KEY_TOKEN);
            explicitlyStopped = savedInstanceState.getBoolean(KEY_EXPLICIT_STOP, false);
        }
        try {
            if (NativeBridge.isServerRunning()) {
                String active = NativeBridge.getActiveToken();
                if (active != null && !active.isEmpty()) {
                    roomToken = active;
                    serverRunning = true;
                    explicitlyStopped = false;
                }
            }
        } catch (Throwable ignored) {
        }
        if (!serverRunning) {
            // New process/room gets a fresh invite. Activity recreation of a running room preserves it.
            roomToken = generateToken(12);
        }

        bindViews();
        wireButtons();
        requestInitialPermissions();
        updateShareLinkAndQr();
    }

    @Override
    protected void onSaveInstanceState(Bundle outState) {
        super.onSaveInstanceState(outState);
        outState.putString(KEY_TOKEN, roomToken);
        outState.putBoolean(KEY_EXPLICIT_STOP, explicitlyStopped);
    }

    @Override
    protected void onResume() {
        super.onResume();
        detectEndedRoom();
        if (!explicitlyStopped) {
            ensureServerStarted();
        }
        updateShareLinkAndQr();
        registerStateReceiver();
        pollHandler.removeCallbacks(pollRunnable);
        pollHandler.post(pollRunnable);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            updateShareLinkAndQr();
            refreshStatsAndUi();
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        pollHandler.removeCallbacks(pollRunnable);
        unregisterStateReceiver();
    }

    @Override
    protected void onDestroy() {
        if (isFinishing() && !AudioShareService.isRunning() && serverRunning) {
            try {
                NativeBridge.stopServer();
            } catch (Throwable t) {
                Log.w(TAG, "stopServer error in onDestroy", t);
            }
            serverRunning = false;
        }
        super.onDestroy();
    }

    private void bindViews() {
        tvStatus = findViewById(R.id.tv_status);
        viewStatusDot = findViewById(R.id.view_status_dot);
        tvListenerCount = findViewById(R.id.tv_listener_count);
        tvClientStats = findViewById(R.id.tv_client_stats);
        tvShareUrl = findViewById(R.id.tv_share_url);
        tvIpNote = findViewById(R.id.tv_ip_note);
        ivQrCode = findViewById(R.id.iv_qr_code);
        btnShareMovie = findViewById(R.id.btn_share_movie);
        btnShareFile = findViewById(R.id.btn_share_file);
        btnTestTone = findViewById(R.id.btn_test_tone);
        btnStopSharing = findViewById(R.id.btn_stop_sharing);
    }

    private void wireButtons() {
        findViewById(R.id.btn_refresh_ip).setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                explicitlyStopped = false;
                ensureServerStarted();
                updateShareLinkAndQr();
                refreshStatsAndUi();
            }
        });

        findViewById(R.id.btn_copy_link).setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                if (currentShareUrl.isEmpty()) {
                    Toast.makeText(MainActivity.this, "Enable hotspot and refresh first", Toast.LENGTH_SHORT).show();
                    return;
                }
                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm != null) {
                    cm.setPrimaryClip(ClipData.newPlainText("TrainSync Link", currentShareUrl));
                    Toast.makeText(MainActivity.this, R.string.copied_toast, Toast.LENGTH_SHORT).show();
                }
            }
        });

        findViewById(R.id.btn_share_link).setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                if (currentShareUrl.isEmpty()) {
                    Toast.makeText(MainActivity.this, "Enable hotspot and refresh first", Toast.LENGTH_SHORT).show();
                    return;
                }
                Intent send = new Intent(Intent.ACTION_SEND);
                send.setType("text/plain");
                send.putExtra(Intent.EXTRA_SUBJECT, "TrainSync Audio Link");
                send.putExtra(Intent.EXTRA_TEXT, currentShareUrl);
                startActivity(Intent.createChooser(send, getString(R.string.share_chooser_title)));
            }
        });

        btnShareMovie.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                startMovieCaptureFlow();
            }
        });

        btnShareFile.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                explicitlyStopped = false;
                if (!ensureServerStarted()) return;
                Intent picker = new Intent(Intent.ACTION_OPEN_DOCUMENT);
                picker.addCategory(Intent.CATEGORY_OPENABLE);
                picker.setType("*/*");
                picker.putExtra(Intent.EXTRA_MIME_TYPES, new String[]{"audio/*", "video/*"});
                picker.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
                startActivityForResult(picker, REQ_OPEN_FILE);
            }
        });

        btnTestTone.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                if (AudioShareService.isRunning()
                        && AudioShareService.getCurrentMode() == AudioShareService.MODE_TONE) {
                    stopSharingAudioOnly();
                } else {
                    explicitlyStopped = false;
                    if (!ensureServerStarted()) return;
                    Intent svc = new Intent(MainActivity.this, AudioShareService.class);
                    svc.setAction(AudioShareService.ACTION_START_TONE);
                    startForegroundService(svc);
                }
            }
        });

        btnStopSharing.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                stopAllSharing();
            }
        });
    }

    private void startMovieCaptureFlow() {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            pendingCaptureAfterPerm = true;
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQ_PERMISSIONS);
            return;
        }
        explicitlyStopped = false;
        if (!ensureServerStarted()) return;
        MediaProjectionManager mpm =
                (MediaProjectionManager) getSystemService(Context.MEDIA_PROJECTION_SERVICE);
        if (mpm != null) {
            startActivityForResult(mpm.createScreenCaptureIntent(), REQ_CAPTURE);
        }
    }

    private void stopSharingAudioOnly() {
        stopService(new Intent(this, AudioShareService.class));
    }

    private void stopAllSharing() {
        explicitlyStopped = true;
        Intent svc = new Intent(this, AudioShareService.class);
        svc.setAction(AudioShareService.ACTION_STOP);
        try {
            stopService(svc);
        } catch (Throwable ignored) {
        }
        try {
            NativeBridge.stopServer();
        } catch (Throwable t) {
            Log.w(TAG, "stopServer error", t);
        }
        serverRunning = false;
        roomToken = generateToken(12);
        updateShareLinkAndQr();
        refreshStatsAndUi();
    }

    // Native room can end while Activity is paused (notification Stop).
    // A cached "running" flag must never resurrect its old invite on resume.
    private void detectEndedRoom() {
        if (!serverRunning) return;
        try {
            if (!NativeBridge.isServerRunning()) {
                serverRunning = false;
                explicitlyStopped = true;
                roomToken = generateToken(12);
                updateShareLinkAndQr();
            }
        } catch (Throwable t) {
            Log.w(TAG, "Native room state check failed", t);
        }
    }

    private boolean ensureServerStarted() {
        try {
            boolean nativeRunning = NativeBridge.isServerRunning();
            if (nativeRunning) {
                String active = NativeBridge.getActiveToken();
                if (active != null && active.equals(roomToken)) {
                    serverRunning = true;
                    return true;
                }
            } else if (serverRunning) {
                // User may explicitly start before the next status poll noticed Stop.
                roomToken = generateToken(12);
            }
            boolean ok = NativeBridge.startServer(SERVER_PORT, roomToken, SAMPLE_RATE, CHANNELS);
            serverRunning = ok;
            if (!ok) {
                Log.w(TAG, "NativeBridge.startServer returned false");
            }
            updateShareLinkAndQr();
        } catch (Throwable t) {
            Log.e(TAG, "Failed to start native server", t);
            serverRunning = false;
        }
        if (!serverRunning) {
            Toast.makeText(this, "Could not start local sharing server", Toast.LENGTH_LONG).show();
        }
        return serverRunning;
    }

    private void requestInitialPermissions() {
        boolean needAudio = checkSelfPermission(Manifest.permission.RECORD_AUDIO)
                != PackageManager.PERMISSION_GRANTED;
        boolean needNotif = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED;

        if (needAudio && needNotif) {
            requestPermissions(new String[]{
                    Manifest.permission.RECORD_AUDIO,
                    Manifest.permission.POST_NOTIFICATIONS
            }, REQ_PERMISSIONS);
        } else if (needAudio) {
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, REQ_PERMISSIONS);
        } else if (needNotif) {
            requestPermissions(new String[]{Manifest.permission.POST_NOTIFICATIONS}, REQ_PERMISSIONS);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode == REQ_PERMISSIONS && pendingCaptureAfterPerm) {
            pendingCaptureAfterPerm = false;
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                startMovieCaptureFlow();
            } else {
                Toast.makeText(this, R.string.permission_audio_needed, Toast.LENGTH_LONG).show();
            }
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == REQ_CAPTURE) {
            if (resultCode == RESULT_OK && data != null) {
                explicitlyStopped = false;
                if (!ensureServerStarted()) return;
                Intent svc = new Intent(this, AudioShareService.class);
                svc.setAction(AudioShareService.ACTION_START_CAPTURE);
                svc.putExtra(AudioShareService.EXTRA_RESULT_CODE, resultCode);
                svc.putExtra(AudioShareService.EXTRA_RESULT_DATA, data);
                startForegroundService(svc);
            }
        } else if (requestCode == REQ_OPEN_FILE) {
            if (resultCode == RESULT_OK && data != null && data.getData() != null) {
                Uri fileUri = data.getData();
                try {
                    getContentResolver().takePersistableUriPermission(
                            fileUri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
                } catch (SecurityException ignored) {
                }
                explicitlyStopped = false;
                if (!ensureServerStarted()) return;
                Intent svc = new Intent(this, AudioShareService.class);
                svc.setAction(AudioShareService.ACTION_START_FILE);
                svc.putExtra(AudioShareService.EXTRA_FILE_URI, fileUri.toString());
                startForegroundService(svc);
            }
        }
    }

    private void updateShareLinkAndQr() {
        if (!serverRunning) {
            currentShareUrl = "";
            lastQrUrl = "";
            tvShareUrl.setText("Start sharing or refresh to open room");
            ivQrCode.setImageBitmap(null);
            return;
        }
        String ip = getBestLocalIpAddress();
        if (ip == null) {
            tvIpNote.setVisibility(View.VISIBLE);
            currentShareUrl = "";
            lastQrUrl = "";
            tvShareUrl.setText("Enable hotspot and refresh");
            ivQrCode.setImageBitmap(null);
            return;
        } else {
            tvIpNote.setVisibility(View.GONE);
        }

        currentShareUrl = "http://" + ip + ":" + SERVER_PORT + "/?t=" + roomToken;
        tvShareUrl.setText(currentShareUrl);

        if (!currentShareUrl.equals(lastQrUrl)) {
            lastQrUrl = currentShareUrl;
            renderQrCode(currentShareUrl);
        }
    }

    private void renderQrCode(String url) {
        try {
            byte[] matrix = NativeBridge.generateQrMatrix(url);
            if (matrix == null || matrix.length == 0) {
                ivQrCode.setImageBitmap(null);
                return;
            }

            int offset = 0;
            int n = (int) Math.round(Math.sqrt(matrix.length));
            if (n * n != matrix.length && matrix.length > 1) {
                int candidate = matrix[0] & 0xFF;
                if (candidate > 0 && candidate * candidate + 1 == matrix.length) {
                    n = candidate;
                    offset = 1;
                }
            }
            if (n <= 0 || offset + n * n > matrix.length) {
                ivQrCode.setImageBitmap(null);
                return;
            }

            int margin = 2;
            int total = n + margin * 2;
            int[] pixels = new int[total * total];
            for (int i = 0; i < pixels.length; i++) {
                pixels[i] = Color.WHITE;
            }
            for (int y = 0; y < n; y++) {
                for (int x = 0; x < n; x++) {
                    byte v = matrix[offset + y * n + x];
                    if (v != 0) {
                        pixels[(y + margin) * total + (x + margin)] = Color.BLACK;
                    }
                }
            }

            Bitmap small = Bitmap.createBitmap(pixels, total, total, Bitmap.Config.ARGB_8888);
            int sizePx = Math.round(200f * getResources().getDisplayMetrics().density);
            Bitmap scaled = Bitmap.createScaledBitmap(small, sizePx, sizePx, false);
            if (scaled != small) {
                small.recycle();
            }
            ivQrCode.setImageBitmap(scaled);
        } catch (Throwable t) {
            Log.w(TAG, "QR generation failed", t);
        }
    }

    private void refreshStatsAndUi() {
        detectEndedRoom();
        int count = 0;
        String statsJson = "";
        if (serverRunning || AudioShareService.isRunning()) {
            try {
                count = Math.max(0, NativeBridge.getConnectedCount());
                String raw = NativeBridge.getClientStatsJson();
                if (raw != null) {
                    statsJson = raw.trim();
                }
            } catch (Throwable t) {
                Log.w(TAG, "Native stats poll error", t);
            }
        }

        tvListenerCount.setText(getString(R.string.listeners_format, count));
        tvClientStats.setText(formatClientStats(count, statsJson));

        boolean active = AudioShareService.isRunning();
        int mode = AudioShareService.getCurrentMode();

        if (active) {
            tvStatus.setText(AudioShareService.getStatusMessage());
            setStatusDotColor(Color.parseColor("#22C55E"));
        } else if (serverRunning) {
            tvStatus.setText(R.string.status_ready);
            setStatusDotColor(Color.parseColor("#38BDF8"));
        } else {
            tvStatus.setText(R.string.status_stopped);
            setStatusDotColor(Color.parseColor("#64748B"));
        }

        btnShareMovie.setBackgroundResource(
                active && mode == AudioShareService.MODE_CAPTURE
                        ? R.drawable.bg_btn_active : R.drawable.bg_btn_primary);
        btnShareFile.setBackgroundResource(
                active && mode == AudioShareService.MODE_FILE
                        ? R.drawable.bg_btn_active : R.drawable.bg_btn_secondary);

        if (active && mode == AudioShareService.MODE_TONE) {
            btnTestTone.setBackgroundResource(R.drawable.bg_btn_active);
            btnTestTone.setText(R.string.btn_test_tone_stop);
        } else {
            btnTestTone.setBackgroundResource(R.drawable.bg_btn_secondary);
            btnTestTone.setText(R.string.btn_test_tone);
        }
    }

    private String formatClientStats(int count, String statsJson) {
        if (count == 0) {
            return serverRunning
                    ? "Server listening on port " + SERVER_PORT + " — waiting for friends"
                    : "Server stopped";
        }
        if (statsJson.isEmpty()) {
            return count + " device(s) connected";
        }
        try {
            if (statsJson.startsWith("{")) {
                JSONObject root = new JSONObject(statsJson);
                long totalFrames = root.optLong("totalFrames", 0L);
                JSONArray arr = root.optJSONArray("clients");
                if (arr == null || arr.length() == 0) {
                    return count + " device(s) connected · " + totalFrames + " frames";
                }
                StringBuilder sb = new StringBuilder();
                int shown = Math.min(arr.length(), 4);
                for (int i = 0; i < shown; i++) {
                    JSONObject obj = arr.optJSONObject(i);
                    if (obj == null) {
                        continue;
                    }
                    if (sb.length() > 0) {
                        sb.append("  |  ");
                    }
                    String addr = obj.optString("addr", "");
                    String label = addr.isEmpty() ? ("#" + obj.optLong("id", i + 1)) : addr.split(":")[0];
                    long sent = obj.optLong("framesSent", 0L);
                    long dropped = obj.optLong("framesDropped", 0L);
                    sb.append(label).append(" (").append(sent).append("f");
                    if (dropped > 0) {
                        sb.append(", -").append(dropped);
                    }
                    sb.append(")");
                }
                if (arr.length() > shown) {
                    sb.append(" (+").append(arr.length() - shown).append(")");
                }
                return sb.length() > 0 ? sb.toString() : count + " device(s) connected";
            }
        } catch (Throwable ignored) {
        }
        return count + " device(s) connected";
    }

    private void setStatusDotColor(int color) {
        if (viewStatusDot.getBackground() instanceof GradientDrawable) {
            ((GradientDrawable) viewStatusDot.getBackground().mutate()).setColor(color);
        }
    }

    private void registerStateReceiver() {
        IntentFilter filter = new IntentFilter(AudioShareService.ACTION_STATE_CHANGED);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            registerReceiver(stateReceiver, filter, Context.RECEIVER_NOT_EXPORTED);
        } else {
            registerReceiver(stateReceiver, filter);
        }
    }

    private void unregisterStateReceiver() {
        try {
            unregisterReceiver(stateReceiver);
        } catch (IllegalArgumentException ignored) {
        }
    }

    /**
     * Finds the best local IPv4 address, strongly preferring hotspot/tethering and Wi-Fi
     * interfaces over cellular (rmnet/ccmni) or VPN (tun) interfaces.
     */
    private static String getBestLocalIpAddress() {
        String bestIp = null;
        int bestScore = Integer.MIN_VALUE;

        try {
            Enumeration<NetworkInterface> interfaces = NetworkInterface.getNetworkInterfaces();
            if (interfaces == null) {
                return null;
            }
            for (NetworkInterface nif : Collections.list(interfaces)) {
                if (!nif.isUp() || nif.isLoopback()) {
                    continue;
                }
                String name = nif.getName() != null ? nif.getName().toLowerCase() : "";
                for (InetAddress addr : Collections.list(nif.getInetAddresses())) {
                    if (addr.isLoopbackAddress() || !(addr instanceof Inet4Address) || !addr.isSiteLocalAddress()) {
                        continue;
                    }
                    String ip = addr.getHostAddress();
                    if (ip == null) {
                        continue;
                    }
                    int score = scoreInterfaceAndIp(name, ip);
                    if (score > bestScore) {
                        bestScore = score;
                        bestIp = ip;
                    }
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "Error inspecting network interfaces", t);
        }

        // Reject cellular-only addresses if nothing else exists? Return null only if < 0?
        // Actually if bestScore < 0 (only rmnet/tun), still better to warn user to turn on Hotspot.
        if (bestScore < 0) {
            return null;
        }
        return bestIp;
    }

    private static int scoreInterfaceAndIp(String ifName, String ip) {
        if (ifName.startsWith("rmnet") || ifName.startsWith("ccmni")
                || ifName.startsWith("pdp") || ifName.startsWith("wwan")
                || ifName.startsWith("clat") || ifName.startsWith("v4-")) {
            return -100;
        }
        if (ifName.startsWith("tun") || ifName.startsWith("tap") || ifName.startsWith("ppp")) {
            return -50;
        }

        int score = 0;
        if (ifName.startsWith("ap") || ifName.startsWith("swlan")
                || ifName.contains("softap") || ifName.startsWith("rndis")
                || ifName.contains("tether")) {
            score += 100;
        } else if (ifName.equals("wlan1") || ifName.equals("wlan2")) {
            score += 85;
        } else if (ifName.startsWith("wlan") || ifName.startsWith("eth")) {
            score += 60;
        } else {
            score += 10;
        }

        if (ip.startsWith("192.168.43.") || ip.startsWith("192.168.49.")) {
            score += 50;
        } else if (ip.startsWith("192.168.")) {
            score += 30;
        } else if (ip.startsWith("10.") || ip.startsWith("172.")) {
            score += 15;
        }
        return score;
    }

    private static String generateToken(int length) {
        SecureRandom rng = new SecureRandom();
        StringBuilder sb = new StringBuilder(length);
        for (int i = 0; i < length; i++) {
            sb.append(TOKEN_CHARS.charAt(rng.nextInt(TOKEN_CHARS.length())));
        }
        return sb.toString();
    }
}
