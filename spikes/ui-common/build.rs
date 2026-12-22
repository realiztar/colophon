//! On Android, compiles the Java half of src/android_bridge.rs (java/, with
//! ColophonAndroid.java and what it uses) to DEX in OUT_DIR/classes.dex,
//! which the library embeds and loads from memory, as Slint does with its own
//! helper. Needs a JDK (JAVA_HOME, else `java` on the PATH) and the Android
//! SDK: android.jar from ANDROID_JAR, else the platform ANDROID_PLATFORM
//! names or the newest one in ANDROID_HOME (or ANDROID_SDK_ROOT); d8 from the
//! newest build-tools there (35 or newer with JDK 21).

use std::env;
use std::path::{Path, PathBuf};

use android_build::{Dexer, JavaBuild};

const JAVA_SOURCES: [&str; 5] = [
    "java/dev/colophon/ColophonAndroid.java",
    "java/dev/colophon/ReadingWidget.java",
    // The media controls, and the service that keeps the book playing.
    "java/dev/colophon/MediaPlayback.java",
    "java/dev/colophon/PlaybackService.java",
    // A book's videos, handed to the app that plays them.
    "java/dev/colophon/MediaFiles.java",
];
/// The app's minimum Android version (the manifests' minSdkVersion).
const MIN_API: u32 = 28;

fn main() {
    println!("cargo:rerun-if-changed=java");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        return;
    }
    let release = env::var("PROFILE").as_deref() == Ok("release");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let classes = out_dir.join("java");
    if classes.exists() {
        let _ = std::fs::remove_dir_all(&classes);
    }
    std::fs::create_dir_all(&classes).unwrap_or_else(|e| panic!("{}: {e}", classes.display()));

    // cargo-ndk sets ANDROID_PLATFORM to the minimum API level, whose
    // platform is rarely installed: then take the newest one.
    let android_jar = android_build::android_jar(None)
        .or_else(newest_android_jar)
        .expect("no android.jar: set ANDROID_JAR to one, or ANDROID_HOME to an Android SDK with a platform");

    let output = JavaBuild::new()
        .files(JAVA_SOURCES)
        .class_path(&android_jar)
        .classes_out_dir(&classes)
        .java_source_version(8)
        .java_target_version(8)
        .debug_info(android_build::DebugInfo {
            line_numbers: !release,
            variables: !release,
            source_files: !release,
        })
        .command()
        .unwrap_or_else(|e| panic!("no Java compiler (set JAVA_HOME to a JDK): {e}"))
        .args(["-encoding", "UTF-8"])
        .output()
        .unwrap_or_else(|e| panic!("could not run javac: {e}"));
    if !output.status.success() {
        panic!("javac failed on {JAVA_SOURCES:?}:\n{}", String::from_utf8_lossy(&output.stderr));
    }

    let output = Dexer::new()
        .android_jar(&android_jar)
        .class_path(&classes)
        .collect_classes(&classes)
        .unwrap_or_else(|e| panic!("{}: {e}", classes.display()))
        .release(release)
        .android_min_api(MIN_API)
        .out_dir(&out_dir)
        .command()
        .unwrap_or_else(|e| panic!("no d8 (set ANDROID_HOME to an Android SDK with build-tools): {e}"))
        .output()
        .unwrap_or_else(|e| panic!("could not run d8: {e}"));
    if !output.status.success() {
        let jdk = android_build::java_home().and_then(|home| android_build::check_javac_version(home).ok());
        panic!(
            "d8 failed{}:\n{}",
            if jdk.is_some_and(|v| v >= 21) { " (JDK 21 needs build-tools 35 or newer)" } else { "" },
            String::from_utf8_lossy(&output.stderr)
        );
    }
    // The loader takes a single DEX file.
    assert!(!out_dir.join("classes2.dex").exists(), "d8 split the helper into several DEX files");
}

/// The android.jar of the newest platform in the SDK.
fn newest_android_jar() -> Option<PathBuf> {
    let platforms = android_build::android_sdk()?.join("platforms");
    std::fs::read_dir(&platforms)
        .ok()?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.join("android.jar").is_file())
        .filter_map(|path| Some((api_level(&path)?, path)))
        .max()
        .map(|(_, path)| path.join("android.jar"))
}

/// 36 for `platforms/android-36`.
fn api_level(platform: &Path) -> Option<u32> {
    platform.file_name()?.to_str()?.strip_prefix("android-")?.parse().ok()
}
