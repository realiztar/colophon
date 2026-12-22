#!/usr/bin/env bash
# Builds a Phase 0 spike as an Android APK, without Gradle: each app is a
# NativeActivity with no Java code of its own, so the APK holds only the
# manifest, the icon, the Rust library and the bundled public-domain books
# (spikes/NAME/books.txt, downloaded by tools/corpus/fetch.sh). A spike whose
# manifest has code (android:hasCode="true": ui-slint, for its playback
# service, which Android creates by name) also gets ui-common's Java helper
# as the APK's classes.dex.
#
# Usage: tools/android/build-apk.sh [OUT_DIR]        (default: out/android)
#
# COLOPHON_SPIKE names the spike, a folder of spikes/: reader (experiment A,
# the default), ui-slint or ui-dioxus (experiment B).
# COLOPHON_ABIS lists the processors to build for, separated by spaces:
# arm64-v8a (phones, the default) and x86_64 (the emulator).
# COLOPHON_PREVIEW=1 gives ui-slint a separate install and private library.
# COLOPHON_BUNDLE_BOOKS=0 omits the optional demonstration books.
# COLOPHON_PROFILE is the Cargo profile: dist (the default, with LTO) or
# release (faster to compile, to iterate).
# COLOPHON_STRIP=debug keeps the library's symbol table (a few MB more), so
# that stack traces of the app name functions; the default strips it all.
#
# Needs the Android SDK (build-tools 35 or newer, any recent platform), the
# NDK (r28 or newer), a JDK, cargo-ndk and the aarch64-linux-android Rust
# target. The SDK comes from ANDROID_HOME (or ANDROID_SDK_ROOT); the NDK from
# ANDROID_NDK_HOME, else the newest one inside the SDK.
#
# Signs with a development key, made on first use: COLOPHON_KEYSTORE
# (default ~/.android/colophon-debug.keystore), password
# COLOPHON_KEYSTORE_PASS (default "android"). Android only updates an app
# signed with the same key: after a key change, uninstall the old build.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
mkdir -p "${1:-out/android}"
out="$(cd "${1:-out/android}" && pwd)"

spike="spikes/${COLOPHON_SPIKE:-reader}"
[[ -f "$spike/Cargo.toml" && -f "$spike/android/AndroidManifest.xml" ]] ||
  { echo "error: $spike is not a spike with an Android manifest" >&2; exit 1; }
package="$(sed -n 's/^name = "\(.*\)"$/\1/p' "$spike/Cargo.toml" | head -1)"
lib="lib${package//-/_}.so"
read -r -a abis <<< "${COLOPHON_ABIS:-arm64-v8a}"
profile="${COLOPHON_PROFILE:-dist}"
strip="${COLOPHON_STRIP:-all}"
min_sdk=28

die() {
  echo "error: $*" >&2
  exit 1
}

[[ "$strip" == all || "$strip" == debug ]] || die "COLOPHON_STRIP is all or debug, not $strip"

rust_target() {
  case "$1" in
    arm64-v8a) echo aarch64-linux-android ;;
    x86_64) echo x86_64-linux-android ;;
    *) die "unsupported ABI $1 (arm64-v8a, x86_64)" ;;
  esac
}

# The newest entry of directory $1 whose name matches $2 and that holds $3.
newest() {
  local dir="$1" pattern="$2" needs="$3" path name names=()
  for path in "$dir"/*; do
    name="${path##*/}"
    if [[ "$name" =~ $pattern && -e "$path/$needs" ]]; then
      names+=("$name")
    fi
  done
  if ((${#names[@]})); then
    echo "$dir/$(printf '%s\n' "${names[@]}" | sort -V | tail -1)"
  fi
}

# --- Tools -------------------------------------------------------------------

sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
[[ -d "$sdk" ]] || die "set ANDROID_HOME to the Android SDK"
build_tools="$(newest "$sdk/build-tools" '^[0-9.]+$' zipalign)"
platform="$(newest "$sdk/platforms" '^android-[0-9]+$' android.jar)"
[[ -n "$build_tools" ]] || die "no build-tools in $sdk"
[[ -n "$platform" ]] || die "no platform in $sdk"
ndk="${ANDROID_NDK_HOME:-}"
[[ -d "$ndk" ]] || ndk="$(newest "$sdk/ndk" '^[0-9.]+$' source.properties)"
[[ -d "$ndk" ]] || die "no Android NDK: install one or set ANDROID_NDK_HOME"
export ANDROID_HOME="$sdk" ANDROID_NDK_HOME="$ndk"
# Slint compiles a Java helper against android.jar. cargo-ndk sets
# ANDROID_PLATFORM to the minimum API level, whose platform is rarely
# installed, so point the build at the platform found here.
export ANDROID_JAR="$platform/android.jar"
llvm="$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin)"
command -v cargo-ndk > /dev/null || die "cargo-ndk is missing: cargo install cargo-ndk"
command -v keytool > /dev/null || die "keytool is missing: install a JDK"
javac="${JAVA_HOME:+$JAVA_HOME/bin/}javac"
has_code=false
if grep -q 'android:hasCode="true"' "$spike/android/AndroidManifest.xml"; then
  has_code=true
  command -v "$javac" > /dev/null || die "javac is missing: install a JDK or set JAVA_HOME"
fi
echo "SDK $sdk"
echo "    $(basename "$build_tools") build-tools, $(basename "$platform"), NDK $(basename "$ndk")"

stage="$out/stage"
rm -rf "$stage"
mkdir -p "$stage/assets/books"

# --- Library -----------------------------------------------------------------

# Shown on the app's results screen, to tell builds apart.
export COLOPHON_BUILD="${COLOPHON_BUILD:-$(git describe --always --dirty 2> /dev/null || echo unknown)}"
echo "== library ($COLOPHON_BUILD, $profile) for ${abis[*]}"
ndk_targets=()
for abi in "${abis[@]}"; do
  rust_target "$abi" > /dev/null
  ndk_targets+=(-t "$abi")
done
cargo ndk "${ndk_targets[@]}" -P "$min_sdk" build --profile "$profile" -p "$package" --lib
for abi in "${abis[@]}"; do
  built="target/$(rust_target "$abi")/$profile/$lib"
  mkdir -p "$stage/lib/$abi" "$out/symbols/$abi"
  # The unstripped library turns addresses in a crash report into code lines.
  cp "$built" "$out/symbols/$abi/$lib"
  "$llvm/llvm-strip" "--strip-$strip" -o "$stage/lib/$abi/$lib" "$built"
  # Android 15 and newer can run with 16 KB memory pages: every loadable
  # segment must be aligned to them, or the app will not start there.
  while read -r align; do
    ((align >= 16384)) || die "$abi/$lib has a segment aligned to $align bytes, not 16 KB"
  done < <("$llvm/llvm-readelf" -lW "$stage/lib/$abi/$lib" | awk '$1 == "LOAD" { print $NF }')
done

# --- Java ----------------------------------------------------------------------

# The same classes ui-common's build.rs compiles into the library, which loads
# them from memory; with them in the APK too, the activity's class loader has
# them first, so the library uses these.
if [[ "$has_code" == true ]]; then
  echo "== java"
  mkdir -p "$stage/classes"
  mapfile -t sources < <(find spikes/ui-common/java -name '*.java' | sort)
  "$javac" -source 8 -target 8 -Xlint:-options -encoding UTF-8 \
    -classpath "$platform/android.jar" -d "$stage/classes" "${sources[@]}"
  mapfile -t classes < <(find "$stage/classes" -name '*.class' | sort)
  "$build_tools/d8" --release --min-api "$min_sdk" --lib "$platform/android.jar" \
    --output "$stage" "${classes[@]}"
fi

# --- Books -------------------------------------------------------------------

echo "== books"
books=()
if [[ "${COLOPHON_BUNDLE_BOOKS:-1}" == 1 ]]; then
  mapfile -t books < <(sed -e 's/#.*//' -e 's/[[:space:]]*$//' -e '/^$/d' "$spike/books.txt")
fi
for book in "${books[@]}"; do
  if [[ ! -s "$book" ]]; then
    tools/corpus/fetch.sh corpus
    break
  fi
done
n=0
for book in "${books[@]}"; do
  [[ -s "$book" ]] || die "missing $book"
  n=$((n + 1))
  # The app sorts the books by name: the number keeps this order.
  cp "$book" "$stage/assets/books/$(printf '%02d' "$n")-$(basename "$book")"
done
ls -1 "$stage/assets/books"

# --- Package -----------------------------------------------------------------

echo "== package"
manifest="$spike/android/AndroidManifest.xml"
if [[ "${COLOPHON_PREVIEW:-0}" == 1 ]]; then
  [[ "$spike" == spikes/ui-slint ]] || die "preview requires ui-slint"
  # Change both the app ID and the file provider's authority. The Java
  # classes keep their fully qualified names.
  sed -e 's/dev\.colophon\.app/dev.colophon.preview/g' \
      -e 's/android:label="Colophon"/android:label="Colophon Preview"/g' \
      "$manifest" > "$stage/AndroidManifest.xml"
  manifest="$stage/AndroidManifest.xml"
fi
version_code="$(git rev-list --count HEAD 2> /dev/null || echo 1)"
"$build_tools/aapt2" compile --dir "$spike/android/res" -o "$stage/res.zip"
# EPUB files are zip archives already: store them as they are (-0 epub).
"$build_tools/aapt2" link -o "$stage/unaligned.apk" \
  --manifest "$manifest" \
  -I "$platform/android.jar" \
  -A "$stage/assets" -0 epub \
  --version-code "$version_code" \
  --version-name "0.0.$version_code ($COLOPHON_BUILD)" \
  "$stage/res.zip"
# Stored, not compressed: Android maps the library straight from the APK
# (extractNativeLibs="false"), once zipalign aligns it to 16 KB. The Java
# code too, which Android can then read in place.
(cd "$stage" && zip -q -0 -X -r unaligned.apk lib)
if [[ -f "$stage/classes.dex" ]]; then
  (cd "$stage" && zip -q -0 -X unaligned.apk classes.dex)
fi
"$build_tools/zipalign" -f -P 16 4 "$stage/unaligned.apk" "$stage/aligned.apk"

# --- Signature ---------------------------------------------------------------

keystore="${COLOPHON_KEYSTORE:-$HOME/.android/colophon-debug.keystore}"
password="${COLOPHON_KEYSTORE_PASS:-android}"
if [[ ! -s "$keystore" ]]; then
  echo "== new development key: $keystore"
  mkdir -p "$(dirname "$keystore")"
  keytool -genkeypair -keystore "$keystore" -storepass "$password" -keypass "$password" \
    -alias colophon -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Colophon development" \
    > /dev/null
fi
apk="$out/$package.apk"
"$build_tools/apksigner" sign --ks "$keystore" --ks-pass "pass:$password" --ks-key-alias colophon \
  --v4-signing-enabled false --out "$apk" "$stage/aligned.apk"
"$build_tools/apksigner" verify "$apk"
"$build_tools/zipalign" -c -P 16 4 "$apk"

echo "== $apk"
echo "   $(du -h "$apk" | cut -f1), versionCode $version_code, sha256 $(sha256sum "$apk" | cut -c1-16)…"
