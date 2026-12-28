#!/data/data/ai.antigem/files/usr/bin/bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
RUST_DIR="$ROOT_DIR/rust"
ANDROID_DIR="$ROOT_DIR/android"
ANDROID_JAR="$ROOT_DIR/.sdk/android.jar"
BUILD_DIR="$ROOT_DIR/.build"
DIST_DIR="$ROOT_DIR/dist"
OUT_APK="$DIST_DIR/TrainSync-arm64.apk"
KEYSTORE="$ANDROID_DIR/.trainsync-debug.keystore"

if [ ! -f "$ANDROID_JAR" ]; then
    echo "ERROR: Missing $ANDROID_JAR" >&2
    exit 1
fi

echo "==> [1/6] Running Rust unit & integration tests..."
cargo test --manifest-path "$RUST_DIR/Cargo.toml"

echo "==> [2/6] Building Rust release library (aarch64-linux-android)..."
cargo build --manifest-path "$RUST_DIR/Cargo.toml" --release --target aarch64-linux-android
SO_PATH="$RUST_DIR/target/aarch64-linux-android/release/libtrainsync.so"
if [ ! -f "$SO_PATH" ]; then
    echo "ERROR: Missing $SO_PATH" >&2
    exit 1
fi

echo "==> Checking ELF dynamic dependencies of libtrainsync.so..."
NEEDED_LIBS="$(readelf -d "$SO_PATH" | grep '(NEEDED)' || true)"
echo "$NEEDED_LIBS"
if echo "$NEEDED_LIBS" | grep -qvE '\[(libc|libdl|libm|liblog|libandroid)\.so\]'; then
    echo "ERROR: Unexpected non-standard dynamic dependency in libtrainsync.so!" >&2
    exit 1
fi

rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR/res_flat" "$BUILD_DIR/gen" "$BUILD_DIR/classes" "$BUILD_DIR/dex" "$BUILD_DIR/apk_stage/lib/arm64-v8a" "$DIST_DIR"

echo "==> [3/6] Compiling Android resources with aapt2..."
aapt2 compile --dir "$ANDROID_DIR/res" -o "$BUILD_DIR/res_flat"
RES_ZIPS=("$BUILD_DIR/res_flat"/*.flat)

aapt2 link \
    -I "$ANDROID_JAR" \
    --manifest "$ANDROID_DIR/AndroidManifest.xml" \
    --java "$BUILD_DIR/gen" \
    --min-sdk-version 29 \
    --target-sdk-version 34 \
    --version-code 1 \
    --version-name "1.0" \
    -o "$BUILD_DIR/base.apk" \
    "${RES_ZIPS[@]}"

echo "==> [4/6] Compiling Java sources and building classes.dex..."
mapfile -t JAVA_SRCS < <(find "$BUILD_DIR/gen" "$ANDROID_DIR/src" -name '*.java' | sort)
javac \
    -source 8 -target 8 \
    -Xlint:all,-options \
    -bootclasspath "$ANDROID_JAR" \
    -d "$BUILD_DIR/classes" \
    "${JAVA_SRCS[@]}"

mapfile -t CLASS_FILES < <(find "$BUILD_DIR/classes" -name '*.class' | sort)
d8 \
    --release \
    --min-api 29 \
    --lib "$ANDROID_JAR" \
    --output "$BUILD_DIR/dex" \
    "${CLASS_FILES[@]}"

echo "==> [5/6] Packaging APK with classes.dex and lib/arm64-v8a/libtrainsync.so..."
cp "$BUILD_DIR/base.apk" "$BUILD_DIR/unsigned.apk"
cp "$BUILD_DIR/dex/classes.dex" "$BUILD_DIR/apk_stage/classes.dex"
cp "$SO_PATH" "$BUILD_DIR/apk_stage/lib/arm64-v8a/libtrainsync.so"

(
    cd "$BUILD_DIR/apk_stage"
    zip -q -r "$BUILD_DIR/unsigned.apk" classes.dex
    zip -q -0 -r "$BUILD_DIR/unsigned.apk" lib/arm64-v8a/libtrainsync.so
)

echo "==> [6/6] Aligning, signing, and verifying APK..."
python3 - "$BUILD_DIR/unsigned.apk" "$BUILD_DIR/aligned.apk" <<'PY'
import struct, sys, zipfile, zlib

src_path, dst_path = sys.argv[1], sys.argv[2]

with zipfile.ZipFile(src_path, 'r') as zin:
    entries = [(info, zin.read(info.filename)) for info in zin.infolist()]

# Re-write zip with 4-byte alignment for stored entries (16384-byte for .so)
out_chunks = []
central_records = []
offset = 0

for info, data in entries:
    is_stored = info.compress_type == zipfile.ZIP_STORED
    align = 16384 if (is_stored and info.filename.endswith('.so')) else (4 if is_stored else 1)

    fname = info.filename.encode('utf-8')
    base_header_len = 30 + len(fname)
    extra_pad = b''
    if align > 1:
        rem = (offset + base_header_len) % align
        if rem != 0:
            pad_len = align - rem
            extra_pad = b'\x00' * pad_len

    crc = zlib.crc32(data) & 0xFFFFFFFF
    if is_stored:
        comp_data = data
        comp_size = len(data)
    else:
        comp_obj = zlib.compressobj(zlib.Z_DEFAULT_COMPRESSION, zlib.DEFLATED, -zlib.MAX_WBITS)
        comp_data = comp_obj.compress(data) + comp_obj.flush()
        comp_size = len(comp_data)

    dos_time = (info.date_time[3] << 11) | (info.date_time[4] << 5) | (info.date_time[5] // 2)
    dos_date = ((max(1980, info.date_time[0]) - 1980) << 9) | (info.date_time[1] << 5) | info.date_time[2]

    local_hdr = struct.pack(
        '<IHHHHHIIIHH',
        0x04034B50, 20, info.flag_bits & ~0x8, info.compress_type,
        dos_time, dos_date, crc, comp_size, len(data), len(fname), len(extra_pad)
    )
    if align > 1:
        assert (offset + len(local_hdr) + len(fname) + len(extra_pad)) % align == 0

    central_hdr = struct.pack(
        '<IHHHHHHIIIHHHHHII',
        0x02014B50, 20, 20, info.flag_bits & ~0x8, info.compress_type,
        dos_time, dos_date, crc, comp_size, len(data), len(fname), 0, 0, 0, 0,
        info.external_attr, offset
    )
    central_records.append(central_hdr + fname)

    chunk = local_hdr + fname + extra_pad + comp_data
    out_chunks.append(chunk)
    offset += len(chunk)

cd_offset = offset
cd_data = b''.join(central_records)
eocd = struct.pack(
    '<IHHHHIIH',
    0x06054B50, 0, 0, len(central_records), len(central_records), len(cd_data), cd_offset, 0
)

with open(dst_path, 'wb') as f:
    for c in out_chunks:
        f.write(c)
    f.write(cd_data)
    f.write(eocd)
PY

if [ ! -f "$KEYSTORE" ]; then
    keytool -genkeypair \
        -keystore "$KEYSTORE" \
        -storepass android \
        -keypass android \
        -alias trainsync \
        -keyalg RSA \
        -keysize 2048 \
        -validity 10000 \
        -dname "CN=TrainSync, O=TrainSync, C=IN" >/dev/null 2>&1
fi

apksigner sign \
    --ks "$KEYSTORE" \
    --ks-pass pass:android \
    --ks-key-alias trainsync \
    --key-pass pass:android \
    --v1-signing-enabled true \
    --v2-signing-enabled true \
    --v3-signing-enabled true \
    --out "$OUT_APK" \
    "$BUILD_DIR/aligned.apk"

apksigner verify --verbose --print-certs "$OUT_APK"
echo "==> APK badging check:"
aapt2 dump badging "$OUT_APK" | head -n 20
echo "==> APK contents:"
unzip -l "$OUT_APK"
ls -lh "$OUT_APK"
echo "BUILD_AND_VERIFY_OK: $OUT_APK"
