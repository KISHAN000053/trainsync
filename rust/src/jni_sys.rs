#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_void};

pub type jboolean = u8;
pub type jbyte = i8;
pub type jchar = u16;
pub type jshort = i16;
pub type jint = i32;
pub type jlong = i64;
pub type jfloat = f32;
pub type jdouble = f64;
pub type jsize = jint;

pub type jobject = *mut c_void;
pub type jclass = jobject;
pub type jstring = jobject;
pub type jarray = jobject;
pub type jobjectArray = jarray;
pub type jbooleanArray = jarray;
pub type jbyteArray = jarray;
pub type jcharArray = jarray;
pub type jshortArray = jarray;
pub type jintArray = jarray;
pub type jlongArray = jarray;
pub type jfloatArray = jarray;
pub type jdoubleArray = jarray;
pub type jthrowable = jobject;
pub type jweak = jobject;

pub type jfieldID = *mut c_void;
pub type jmethodID = *mut c_void;
pub type jobjectRefType = jint;

pub const JNI_FALSE: jboolean = 0;
pub const JNI_TRUE: jboolean = 1;

pub const JNI_VERSION_1_1: jint = 0x0001_0001;
pub const JNI_VERSION_1_2: jint = 0x0001_0002;
pub const JNI_VERSION_1_4: jint = 0x0001_0004;
pub const JNI_VERSION_1_6: jint = 0x0001_0006;

pub const JNI_OK: jint = 0;
pub const JNI_ERR: jint = -1;
pub const JNI_EDETACHED: jint = -2;
pub const JNI_EVERSION: jint = -3;

pub type JNIEnv = *const JNINativeInterface;
pub type JavaVM = *const JNIInvokeInterface;

#[repr(C)]
pub union jvalue {
    pub z: jboolean,
    pub b: jbyte,
    pub c: jchar,
    pub s: jshort,
    pub i: jint,
    pub j: jlong,
    pub f: jfloat,
    pub d: jdouble,
    pub l: jobject,
}

#[repr(C)]
pub struct JNINativeMethod {
    pub name: *const c_char,
    pub signature: *const c_char,
    pub fnPtr: *mut c_void,
}

#[repr(C)]
pub struct JNIInvokeInterface {
    pub reserved0: *mut c_void,
    pub reserved1: *mut c_void,
    pub reserved2: *mut c_void,
    pub DestroyJavaVM: Option<unsafe extern "C" fn(vm: *mut JavaVM) -> jint>,
    pub AttachCurrentThread:
        Option<unsafe extern "C" fn(vm: *mut JavaVM, p_env: *mut *mut JNIEnv, thr_args: *mut c_void) -> jint>,
    pub DetachCurrentThread: Option<unsafe extern "C" fn(vm: *mut JavaVM) -> jint>,
    pub GetEnv: Option<unsafe extern "C" fn(vm: *mut JavaVM, env: *mut *mut c_void, version: jint) -> jint>,
    pub AttachCurrentThreadAsDaemon:
        Option<unsafe extern "C" fn(vm: *mut JavaVM, p_env: *mut *mut JNIEnv, thr_args: *mut c_void) -> jint>,
}

/// Complete JNI 1.6 JNINativeInterface vtable (233 slots, indices 0..=232).
#[repr(C)]
pub struct JNINativeInterface {
    // 0..=3
    pub reserved0: *mut c_void,
    pub reserved1: *mut c_void,
    pub reserved2: *mut c_void,
    pub reserved3: *mut c_void,

    // 4
    pub GetVersion: Option<unsafe extern "C" fn(env: *mut JNIEnv) -> jint>,

    // 5..=6
    pub DefineClass: Option<
        unsafe extern "C" fn(
            env: *mut JNIEnv,
            name: *const c_char,
            loader: jobject,
            buf: *const jbyte,
            len: jsize,
        ) -> jclass,
    >,
    pub FindClass: Option<unsafe extern "C" fn(env: *mut JNIEnv, name: *const c_char) -> jclass>,

    // 7..=9
    pub FromReflectedMethod: Option<unsafe extern "C" fn(env: *mut JNIEnv, method: jobject) -> jmethodID>,
    pub FromReflectedField: Option<unsafe extern "C" fn(env: *mut JNIEnv, field: jobject) -> jfieldID>,
    pub ToReflectedMethod: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, cls: jclass, method_id: jmethodID, is_static: jboolean) -> jobject,
    >,

    // 10..=12
    pub GetSuperclass: Option<unsafe extern "C" fn(env: *mut JNIEnv, sub: jclass) -> jclass>,
    pub IsAssignableFrom: Option<unsafe extern "C" fn(env: *mut JNIEnv, sub: jclass, sup: jclass) -> jboolean>,
    pub ToReflectedField: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, cls: jclass, field_id: jfieldID, is_static: jboolean) -> jobject,
    >,

    // 13..=18
    pub Throw: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jthrowable) -> jint>,
    pub ThrowNew: Option<unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass, msg: *const c_char) -> jint>,
    pub ExceptionOccurred: Option<unsafe extern "C" fn(env: *mut JNIEnv) -> jthrowable>,
    pub ExceptionDescribe: Option<unsafe extern "C" fn(env: *mut JNIEnv)>,
    pub ExceptionClear: Option<unsafe extern "C" fn(env: *mut JNIEnv)>,
    pub FatalError: Option<unsafe extern "C" fn(env: *mut JNIEnv, msg: *const c_char)>,

    // 19..=20
    pub PushLocalFrame: Option<unsafe extern "C" fn(env: *mut JNIEnv, capacity: jint) -> jint>,
    pub PopLocalFrame: Option<unsafe extern "C" fn(env: *mut JNIEnv, result: jobject) -> jobject>,

    // 21..=26
    pub NewGlobalRef: Option<unsafe extern "C" fn(env: *mut JNIEnv, lobj: jobject) -> jobject>,
    pub DeleteGlobalRef: Option<unsafe extern "C" fn(env: *mut JNIEnv, gref: jobject)>,
    pub DeleteLocalRef: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jobject)>,
    pub IsSameObject: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj1: jobject, obj2: jobject) -> jboolean>,
    pub NewLocalRef: Option<unsafe extern "C" fn(env: *mut JNIEnv, ref_: jobject) -> jobject>,
    pub EnsureLocalCapacity: Option<unsafe extern "C" fn(env: *mut JNIEnv, capacity: jint) -> jint>,

    // 27..=30
    pub AllocObject: Option<unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass) -> jobject>,
    pub NewObject: *const c_void,
    pub NewObjectV: *const c_void,
    pub NewObjectA: Option<unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass, method_id: jmethodID, args: *const jvalue) -> jobject>,

    // 31..=33
    pub GetObjectClass: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jobject) -> jclass>,
    pub IsInstanceOf: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jobject, clazz: jclass) -> jboolean>,
    pub GetMethodID: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass, name: *const c_char, sig: *const c_char) -> jmethodID,
    >,

    // 34..=63 (Call*Method, Call*MethodV, Call*MethodA: 10 types * 3 = 30 slots)
    pub CallObjectMethod: *const c_void,
    pub CallObjectMethodV: *const c_void,
    pub CallObjectMethodA: *const c_void,
    pub CallBooleanMethod: *const c_void,
    pub CallBooleanMethodV: *const c_void,
    pub CallBooleanMethodA: *const c_void,
    pub CallByteMethod: *const c_void,
    pub CallByteMethodV: *const c_void,
    pub CallByteMethodA: *const c_void,
    pub CallCharMethod: *const c_void,
    pub CallCharMethodV: *const c_void,
    pub CallCharMethodA: *const c_void,
    pub CallShortMethod: *const c_void,
    pub CallShortMethodV: *const c_void,
    pub CallShortMethodA: *const c_void,
    pub CallIntMethod: *const c_void,
    pub CallIntMethodV: *const c_void,
    pub CallIntMethodA: *const c_void,
    pub CallLongMethod: *const c_void,
    pub CallLongMethodV: *const c_void,
    pub CallLongMethodA: *const c_void,
    pub CallFloatMethod: *const c_void,
    pub CallFloatMethodV: *const c_void,
    pub CallFloatMethodA: *const c_void,
    pub CallDoubleMethod: *const c_void,
    pub CallDoubleMethodV: *const c_void,
    pub CallDoubleMethodA: *const c_void,
    pub CallVoidMethod: *const c_void,
    pub CallVoidMethodV: *const c_void,
    pub CallVoidMethodA: *const c_void,

    // 64..=93 (CallNonvirtual*Method: 10 types * 3 = 30 slots)
    pub CallNonvirtualObjectMethod: *const c_void,
    pub CallNonvirtualObjectMethodV: *const c_void,
    pub CallNonvirtualObjectMethodA: *const c_void,
    pub CallNonvirtualBooleanMethod: *const c_void,
    pub CallNonvirtualBooleanMethodV: *const c_void,
    pub CallNonvirtualBooleanMethodA: *const c_void,
    pub CallNonvirtualByteMethod: *const c_void,
    pub CallNonvirtualByteMethodV: *const c_void,
    pub CallNonvirtualByteMethodA: *const c_void,
    pub CallNonvirtualCharMethod: *const c_void,
    pub CallNonvirtualCharMethodV: *const c_void,
    pub CallNonvirtualCharMethodA: *const c_void,
    pub CallNonvirtualShortMethod: *const c_void,
    pub CallNonvirtualShortMethodV: *const c_void,
    pub CallNonvirtualShortMethodA: *const c_void,
    pub CallNonvirtualIntMethod: *const c_void,
    pub CallNonvirtualIntMethodV: *const c_void,
    pub CallNonvirtualIntMethodA: *const c_void,
    pub CallNonvirtualLongMethod: *const c_void,
    pub CallNonvirtualLongMethodV: *const c_void,
    pub CallNonvirtualLongMethodA: *const c_void,
    pub CallNonvirtualFloatMethod: *const c_void,
    pub CallNonvirtualFloatMethodV: *const c_void,
    pub CallNonvirtualFloatMethodA: *const c_void,
    pub CallNonvirtualDoubleMethod: *const c_void,
    pub CallNonvirtualDoubleMethodV: *const c_void,
    pub CallNonvirtualDoubleMethodA: *const c_void,
    pub CallNonvirtualVoidMethod: *const c_void,
    pub CallNonvirtualVoidMethodV: *const c_void,
    pub CallNonvirtualVoidMethodA: *const c_void,

    // 94
    pub GetFieldID: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass, name: *const c_char, sig: *const c_char) -> jfieldID,
    >,

    // 95..=103 (Get*Field: 9 slots)
    pub GetObjectField: *const c_void,
    pub GetBooleanField: *const c_void,
    pub GetByteField: *const c_void,
    pub GetCharField: *const c_void,
    pub GetShortField: *const c_void,
    pub GetIntField: *const c_void,
    pub GetLongField: *const c_void,
    pub GetFloatField: *const c_void,
    pub GetDoubleField: *const c_void,

    // 104..=112 (Set*Field: 9 slots)
    pub SetObjectField: *const c_void,
    pub SetBooleanField: *const c_void,
    pub SetByteField: *const c_void,
    pub SetCharField: *const c_void,
    pub SetShortField: *const c_void,
    pub SetIntField: *const c_void,
    pub SetLongField: *const c_void,
    pub SetFloatField: *const c_void,
    pub SetDoubleField: *const c_void,

    // 113
    pub GetStaticMethodID: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass, name: *const c_char, sig: *const c_char) -> jmethodID,
    >,

    // 114..=143 (CallStatic*Method: 10 types * 3 = 30 slots)
    pub CallStaticObjectMethod: *const c_void,
    pub CallStaticObjectMethodV: *const c_void,
    pub CallStaticObjectMethodA: *const c_void,
    pub CallStaticBooleanMethod: *const c_void,
    pub CallStaticBooleanMethodV: *const c_void,
    pub CallStaticBooleanMethodA: *const c_void,
    pub CallStaticByteMethod: *const c_void,
    pub CallStaticByteMethodV: *const c_void,
    pub CallStaticByteMethodA: *const c_void,
    pub CallStaticCharMethod: *const c_void,
    pub CallStaticCharMethodV: *const c_void,
    pub CallStaticCharMethodA: *const c_void,
    pub CallStaticShortMethod: *const c_void,
    pub CallStaticShortMethodV: *const c_void,
    pub CallStaticShortMethodA: *const c_void,
    pub CallStaticIntMethod: *const c_void,
    pub CallStaticIntMethodV: *const c_void,
    pub CallStaticIntMethodA: *const c_void,
    pub CallStaticLongMethod: *const c_void,
    pub CallStaticLongMethodV: *const c_void,
    pub CallStaticLongMethodA: *const c_void,
    pub CallStaticFloatMethod: *const c_void,
    pub CallStaticFloatMethodV: *const c_void,
    pub CallStaticFloatMethodA: *const c_void,
    pub CallStaticDoubleMethod: *const c_void,
    pub CallStaticDoubleMethodV: *const c_void,
    pub CallStaticDoubleMethodA: *const c_void,
    pub CallStaticVoidMethod: *const c_void,
    pub CallStaticVoidMethodV: *const c_void,
    pub CallStaticVoidMethodA: *const c_void,

    // 144
    pub GetStaticFieldID: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass, name: *const c_char, sig: *const c_char) -> jfieldID,
    >,

    // 145..=153 (GetStatic*Field: 9 slots)
    pub GetStaticObjectField: *const c_void,
    pub GetStaticBooleanField: *const c_void,
    pub GetStaticByteField: *const c_void,
    pub GetStaticCharField: *const c_void,
    pub GetStaticShortField: *const c_void,
    pub GetStaticIntField: *const c_void,
    pub GetStaticLongField: *const c_void,
    pub GetStaticFloatField: *const c_void,
    pub GetStaticDoubleField: *const c_void,

    // 154..=162 (SetStatic*Field: 9 slots)
    pub SetStaticObjectField: *const c_void,
    pub SetStaticBooleanField: *const c_void,
    pub SetStaticByteField: *const c_void,
    pub SetStaticCharField: *const c_void,
    pub SetStaticShortField: *const c_void,
    pub SetStaticIntField: *const c_void,
    pub SetStaticLongField: *const c_void,
    pub SetStaticFloatField: *const c_void,
    pub SetStaticDoubleField: *const c_void,

    // 163..=170 (String operations)
    pub NewString: Option<unsafe extern "C" fn(env: *mut JNIEnv, unicode: *const jchar, len: jsize) -> jstring>,
    pub GetStringLength: Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring) -> jsize>,
    pub GetStringChars:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, is_copy: *mut jboolean) -> *const jchar>,
    pub ReleaseStringChars: Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, chars: *const jchar)>,
    pub NewStringUTF: Option<unsafe extern "C" fn(env: *mut JNIEnv, utf: *const c_char) -> jstring>,
    pub GetStringUTFLength: Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring) -> jsize>,
    pub GetStringUTFChars:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, is_copy: *mut jboolean) -> *const c_char>,
    pub ReleaseStringUTFChars: Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, chars: *const c_char)>,

    // 171..=174 (Array base & object array)
    pub GetArrayLength: Option<unsafe extern "C" fn(env: *mut JNIEnv, array: jarray) -> jsize>,
    pub NewObjectArray:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize, clazz: jclass, init: jobject) -> jobjectArray>,
    pub GetObjectArrayElement:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, array: jobjectArray, index: jsize) -> jobject>,
    pub SetObjectArrayElement:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, array: jobjectArray, index: jsize, val: jobject)>,

    // 175..=182 (New*Array: 8 slots)
    pub NewBooleanArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jbooleanArray>,
    pub NewByteArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jbyteArray>,
    pub NewCharArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jcharArray>,
    pub NewShortArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jshortArray>,
    pub NewIntArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jintArray>,
    pub NewLongArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jlongArray>,
    pub NewFloatArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jfloatArray>,
    pub NewDoubleArray: Option<unsafe extern "C" fn(env: *mut JNIEnv, len: jsize) -> jdoubleArray>,

    // 183..=190 (Get*ArrayElements: 8 slots)
    pub GetBooleanArrayElements: *const c_void,
    pub GetByteArrayElements: *const c_void,
    pub GetCharArrayElements: *const c_void,
    pub GetShortArrayElements: *const c_void,
    pub GetIntArrayElements: *const c_void,
    pub GetLongArrayElements: *const c_void,
    pub GetFloatArrayElements: *const c_void,
    pub GetDoubleArrayElements: *const c_void,

    // 191..=198 (Release*ArrayElements: 8 slots)
    pub ReleaseBooleanArrayElements: *const c_void,
    pub ReleaseByteArrayElements: *const c_void,
    pub ReleaseCharArrayElements: *const c_void,
    pub ReleaseShortArrayElements: *const c_void,
    pub ReleaseIntArrayElements: *const c_void,
    pub ReleaseLongArrayElements: *const c_void,
    pub ReleaseFloatArrayElements: *const c_void,
    pub ReleaseDoubleArrayElements: *const c_void,

    // 199..=206 (Get*ArrayRegion: 8 slots)
    pub GetBooleanArrayRegion: *const c_void,
    pub GetByteArrayRegion: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, array: jbyteArray, start: jsize, len: jsize, buf: *mut jbyte),
    >,
    pub GetCharArrayRegion: *const c_void,
    pub GetShortArrayRegion: *const c_void,
    pub GetIntArrayRegion: *const c_void,
    pub GetLongArrayRegion: *const c_void,
    pub GetFloatArrayRegion: *const c_void,
    pub GetDoubleArrayRegion: *const c_void,

    // 207..=214 (Set*ArrayRegion: 8 slots)
    pub SetBooleanArrayRegion: *const c_void,
    pub SetByteArrayRegion: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, array: jbyteArray, start: jsize, len: jsize, buf: *const jbyte),
    >,
    pub SetCharArrayRegion: *const c_void,
    pub SetShortArrayRegion: *const c_void,
    pub SetIntArrayRegion: *const c_void,
    pub SetLongArrayRegion: *const c_void,
    pub SetFloatArrayRegion: *const c_void,
    pub SetDoubleArrayRegion: *const c_void,

    // 215..=219
    pub RegisterNatives: Option<
        unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass, methods: *const JNINativeMethod, n_methods: jint) -> jint,
    >,
    pub UnregisterNatives: Option<unsafe extern "C" fn(env: *mut JNIEnv, clazz: jclass) -> jint>,
    pub MonitorEnter: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jobject) -> jint>,
    pub MonitorExit: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jobject) -> jint>,
    pub GetJavaVM: Option<unsafe extern "C" fn(env: *mut JNIEnv, vm: *mut *mut JavaVM) -> jint>,

    // 220..=221
    pub GetStringRegion:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, start: jsize, len: jsize, buf: *mut jchar)>,
    pub GetStringUTFRegion:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, start: jsize, len: jsize, buf: *mut c_char)>,

    // 222..=223
    pub GetPrimitiveArrayCritical:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, array: jarray, is_copy: *mut jboolean) -> *mut c_void>,
    pub ReleasePrimitiveArrayCritical:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, array: jarray, carray: *mut c_void, mode: jint)>,

    // 224..=225
    pub GetStringCritical:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, is_copy: *mut jboolean) -> *const jchar>,
    pub ReleaseStringCritical: Option<unsafe extern "C" fn(env: *mut JNIEnv, str_: jstring, cstr: *const jchar)>,

    // 226..=227
    pub NewWeakGlobalRef: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jobject) -> jweak>,
    pub DeleteWeakGlobalRef: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jweak)>,

    // 228
    pub ExceptionCheck: Option<unsafe extern "C" fn(env: *mut JNIEnv) -> jboolean>,

    // 229..=231
    pub NewDirectByteBuffer:
        Option<unsafe extern "C" fn(env: *mut JNIEnv, address: *mut c_void, capacity: jlong) -> jobject>,
    pub GetDirectBufferAddress: Option<unsafe extern "C" fn(env: *mut JNIEnv, buf: jobject) -> *mut c_void>,
    pub GetDirectBufferCapacity: Option<unsafe extern "C" fn(env: *mut JNIEnv, buf: jobject) -> jlong>,

    // 232 (JNI 1.6)
    pub GetObjectRefType: Option<unsafe extern "C" fn(env: *mut JNIEnv, obj: jobject) -> jobjectRefType>,
}

#[inline]
unsafe fn vtable<'a>(env: *mut JNIEnv) -> Option<&'a JNINativeInterface> {
    if env.is_null() {
        return None;
    }
    let table = *env;
    if table.is_null() {
        return None;
    }
    Some(&*table)
}

/// Converts a Java `jstring` into a Rust `String`. Returns `None` if `env` or `s` is null.
pub unsafe fn jstring_to_string(env: *mut JNIEnv, s: jstring) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let vt = vtable(env)?;
    let get_chars = vt.GetStringUTFChars?;
    let release_chars = vt.ReleaseStringUTFChars?;
    let ptr = get_chars(env, s, std::ptr::null_mut());
    if ptr.is_null() {
        return None;
    }
    let out = CStr::from_ptr(ptr).to_string_lossy().into_owned();
    release_chars(env, s, ptr);
    Some(out)
}

/// Creates a Java `jstring` from a Rust `&str`. Replaces interior NUL bytes if present.
pub unsafe fn string_to_jstring(env: *mut JNIEnv, s: &str) -> jstring {
    let Some(vt) = vtable(env) else {
        return std::ptr::null_mut();
    };
    let Some(new_str) = vt.NewStringUTF else {
        return std::ptr::null_mut();
    };
    let cstr = match CString::new(s) {
        Ok(c) => c,
        Err(_) => {
            let clean: String = s.chars().map(|c| if c == '\0' { ' ' } else { c }).collect();
            CString::new(clean).unwrap_or_default()
        }
    };
    new_str(env, cstr.as_ptr())
}

/// Copies up to `max_len` bytes from a Java `jbyteArray` into a `Vec<u8>`.
pub unsafe fn jbytearray_to_vec(env: *mut JNIEnv, arr: jbyteArray, max_len: Option<usize>) -> Option<Vec<u8>> {
    if arr.is_null() {
        return None;
    }
    let vt = vtable(env)?;
    let get_len = vt.GetArrayLength?;
    let get_region = vt.GetByteArrayRegion?;
    let arr_len = get_len(env, arr);
    if arr_len <= 0 {
        return Some(Vec::new());
    }
    let copy_len = match max_len {
        Some(m) => (arr_len as usize).min(m),
        None => arr_len as usize,
    };
    if copy_len == 0 {
        return Some(Vec::new());
    }
    let mut buf = vec![0u8; copy_len];
    get_region(env, arr, 0, copy_len as jsize, buf.as_mut_ptr() as *mut jbyte);
    Some(buf)
}

/// Allocates a Java `jbyteArray` and populates it with `data`.
pub unsafe fn vec_to_jbytearray(env: *mut JNIEnv, data: &[u8]) -> jbyteArray {
    let Some(vt) = vtable(env) else {
        return std::ptr::null_mut();
    };
    let Some(new_arr) = vt.NewByteArray else {
        return std::ptr::null_mut();
    };
    let Some(set_region) = vt.SetByteArrayRegion else {
        return std::ptr::null_mut();
    };
    let Ok(len) = jsize::try_from(data.len()) else {
        return std::ptr::null_mut();
    };
    let arr = new_arr(env, len);
    if arr.is_null() {
        return std::ptr::null_mut();
    }
    if len > 0 {
        set_region(env, arr, 0, len, data.as_ptr() as *const jbyte);
    }
    arr
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn verify_jni_vtable_slots() {
        let ptr_sz = size_of::<*const c_void>();
        assert_eq!(size_of::<JNINativeInterface>(), 233 * ptr_sz);
        assert_eq!(offset_of!(JNINativeInterface, GetVersion) / ptr_sz, 4);
        assert_eq!(offset_of!(JNINativeInterface, NewStringUTF) / ptr_sz, 167);
        assert_eq!(offset_of!(JNINativeInterface, GetStringUTFLength) / ptr_sz, 168);
        assert_eq!(offset_of!(JNINativeInterface, GetStringUTFChars) / ptr_sz, 169);
        assert_eq!(offset_of!(JNINativeInterface, ReleaseStringUTFChars) / ptr_sz, 170);
        assert_eq!(offset_of!(JNINativeInterface, GetArrayLength) / ptr_sz, 171);
        assert_eq!(offset_of!(JNINativeInterface, NewByteArray) / ptr_sz, 176);
        assert_eq!(offset_of!(JNINativeInterface, GetByteArrayRegion) / ptr_sz, 200);
        assert_eq!(offset_of!(JNINativeInterface, SetByteArrayRegion) / ptr_sz, 208);
        assert_eq!(offset_of!(JNINativeInterface, GetObjectRefType) / ptr_sz, 232);
    }
}
