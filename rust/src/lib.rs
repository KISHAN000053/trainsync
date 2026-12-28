pub mod hub;
pub mod jni_sys;
pub mod proto;
pub mod qr;
pub mod server;

use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, RwLock};

use jni_sys::{
    jboolean, jbyteArray, jclass, jint, jlong, jstring, jbytearray_to_vec, jstring_to_string,
    string_to_jstring, vec_to_jbytearray, JNIEnv, JNI_FALSE, JNI_TRUE,
};
use server::ServerHandle;

static SERVER_STATE: RwLock<Option<Arc<ServerHandle>>> = RwLock::new(None);

fn current_server() -> Option<Arc<ServerHandle>> {
    SERVER_STATE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .cloned()
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_startServer(
    env: *mut JNIEnv,
    _cls: jclass,
    port: jint,
    token: jstring,
    sample_rate: jint,
    channels: jint,
) -> jboolean {
    let res = panic::catch_unwind(AssertUnwindSafe(|| {
        if !(0..=65_535).contains(&port)
            || !(8_000..=192_000).contains(&sample_rate)
            || !(1..=8).contains(&channels)
        {
            return JNI_FALSE;
        }

        let token_str = jstring_to_string(env, token).unwrap_or_default();

        // If already running with the exact same port, token, sample_rate, and channels,
        // keep the active server alive so Activity recreation never drops listeners.
        if let Some(existing) = current_server() {
            if existing.is_running()
                && existing.port() == port as u16
                && existing.token() == token_str
                && existing.hub().sample_rate() == sample_rate as u32
                && existing.hub().channels() == channels as u8
            {
                return JNI_TRUE;
            }
        }

        // Stop any previously running instance outside the lock to avoid blocking readers.
        let prev = SERVER_STATE
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(old) = prev {
            old.stop();
        }

        match ServerHandle::start(port as u16, token_str, sample_rate as u32, channels as u8) {
            Ok(srv) => {
                let mut guard = SERVER_STATE.write().unwrap_or_else(|e| e.into_inner());
                *guard = Some(Arc::new(srv));
                JNI_TRUE
            }
            Err(_) => JNI_FALSE,
        }
    }));
    res.unwrap_or(JNI_FALSE)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_stopServer(
    _env: *mut JNIEnv,
    _cls: jclass,
) {
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        let prev = SERVER_STATE
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(srv) = prev {
            srv.stop();
        }
    }));
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_pushAudioFrame(
    env: *mut JNIEnv,
    _cls: jclass,
    pcm_bytes: jbyteArray,
    length: jint,
    _timestamp_ms: jlong,
) {
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        if length <= 0 || pcm_bytes.is_null() {
            return;
        }
        let Some(srv) = current_server() else {
            return;
        };
        let Some(pcm) = jbytearray_to_vec(env, pcm_bytes, Some(length as usize)) else {
            return;
        };
        if !pcm.is_empty() {
            // Stamp at native ingress, using the exact clock returned by WS clock pongs.
            // Keep the JNI argument for compatibility with the Java bridge.
            srv.hub().push_audio_frame(&pcm, proto::now_epoch_ms());
        }
    }));
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_getConnectedCount(
    _env: *mut JNIEnv,
    _cls: jclass,
) -> jint {
    let res = panic::catch_unwind(AssertUnwindSafe(|| {
        current_server()
            .map(|srv| srv.hub().connected_count() as jint)
            .unwrap_or(0)
    }));
    res.unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_getClientStatsJson(
    env: *mut JNIEnv,
    _cls: jclass,
) -> jstring {
    let res = panic::catch_unwind(AssertUnwindSafe(|| {
        let json = match current_server() {
            Some(srv) => srv.hub().stats_json(),
            None => {
                "{\"connected\":0,\"maxClients\":8,\"sampleRate\":0,\"channels\":0,\"totalFrames\":0,\"totalBytes\":0,\"clients\":[]}".to_string()
            }
        };
        string_to_jstring(env, &json)
    }));
    res.unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_isServerRunning(
    _env: *mut JNIEnv,
    _cls: jclass,
) -> jboolean {
    let res = panic::catch_unwind(AssertUnwindSafe(|| {
        match current_server() {
            Some(srv) if srv.is_running() => JNI_TRUE,
            _ => JNI_FALSE,
        }
    }));
    res.unwrap_or(JNI_FALSE)
}

#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_getActiveToken(
    env: *mut JNIEnv,
    _cls: jclass,
) -> jstring {
    let res = panic::catch_unwind(AssertUnwindSafe(|| {
        let tok = current_server()
            .filter(|srv| srv.is_running())
            .map(|srv| srv.token().to_string())
            .unwrap_or_default();
        string_to_jstring(env, &tok)
    }));
    res.unwrap_or(std::ptr::null_mut())
}

/// Generates a QR matrix for `text` and returns `[side as u8, ...modules]`
/// where `modules` is `side * side` row-major bytes of `0` (light) / `1` (dark).
#[no_mangle]
pub unsafe extern "C" fn Java_com_trainsync_app_NativeBridge_generateQrMatrix(
    env: *mut JNIEnv,
    _cls: jclass,
    text: jstring,
) -> jbyteArray {
    let res = panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(input) = jstring_to_string(env, text) else {
            return std::ptr::null_mut();
        };
        let Ok((side, modules)) = qr::encode_qr(input.as_bytes()) else {
            return std::ptr::null_mut();
        };
        let mut out = Vec::with_capacity(1 + modules.len());
        out.push(side);
        out.extend_from_slice(&modules);
        vec_to_jbytearray(env, &out)
    }));
    res.unwrap_or(std::ptr::null_mut())
}
