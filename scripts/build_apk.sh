#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
RUST_DIR="$ROOT_DIR/rust"
ANDROID_DIR="$ROOT_DIR/android"
ANDROID_JAR="${ANDROID_JAR:-$ROOT_DIR/.sdk/android.jar}"
BUILD_DIR="$ROOT_DIR/.build"
DIST_DIR="$ROOT_DIR/dist"
OUT_APK="$DIST_DIR/TrainSync-arm64.apk"
KEYSTORE="${TRAINSYNC_TEST_KEYSTORE:-$ANDROID_DIR/.trainsync-debug.keystore}"
VERSION_CODE="${VERSION_CODE:-2}"
VERSION_NAME="${VERSION_NAME:-1.1.0-rc}"

if [ ! -f "$ANDROID_JAR" ]; then
    echo "ERROR: Missing $ANDROID_JAR" >&2
    exit 1
fi

for tool in cargo readelf aapt2 d8 javac keytool zip zipalign apksigner; do
    command -v "$tool" >/dev/null || { echo "ERROR: Missing $tool" >&2; exit 1; }
done

echo "==> [1/6] Running Rust unit & integration tests..."
cargo test --locked --manifest-path "$RUST_DIR/Cargo.toml"

echo "==> [2/6] Building Rust release library (aarch64-linux-android)..."
cargo build --locked --manifest-path "$RUST_DIR/Cargo.toml" --release --target aarch64-linux-android
SO_PATH="${CARGO_TARGET_DIR:-$RUST_DIR/target}/aarch64-linux-android/release/libtrainsync.so"
if [ ! -f "$SO_PATH" ]; then
    echo "ERROR: Missing $SO_PATH" >&2
    exit 1
fi

echo "==> Checking ELF dynamic dependencies of libtrainsync.so..."
NEEDED_LIBS="$(readelf -d "$SO_PATH" | grep '(NEEDED)' || true)"
echo "$NEEDED_LIBS"
if [[ -n "$NEEDED_LIBS" ]] && echo "$NEEDED_LIBS" | grep -qvE '\[(libc|libdl|libm|liblog|libandroid)\.so\]'; then
    echo "ERROR: Unexpected non-standard dynamic dependency in libtrainsync.so!" >&2
    exit 1
fi

# Every PT_LOAD segment must support 16 KiB pages; ZIP alignment alone is insufficient.
readelf -lW "$SO_PATH" | awk '
    $1 == "LOAD" { n++; if ($NF != "0x4000" && $NF != "0x10000" && $NF != "0x200000") bad=1 }
    END { exit (!n || bad) }'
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
    --version-code "$VERSION_CODE" \
    --version-name "$VERSION_NAME" \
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
zipalign -f -P 16 4 "$BUILD_DIR/unsigned.apk" "$BUILD_DIR/aligned.apk"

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
zipalign -c -P 16 4 "$OUT_APK"
echo "==> APK badging check:"
aapt2 dump badging "$OUT_APK" > "$BUILD_DIR/badging.txt"
sed -n '1,20p' "$BUILD_DIR/badging.txt"
echo "==> APK contents:"
unzip -l "$OUT_APK"
ls -lh "$OUT_APK"
echo "TEST-KEY APK: not a signed update for an existing release installation."
echo "BUILD_AND_VERIFY_OK: $OUT_APK"
