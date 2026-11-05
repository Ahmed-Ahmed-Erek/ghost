-keep class io.flutter.app.** { *; }
-keep class io.flutter.plugin.** { *; }
-keep class io.flutter.util.** { *; }
-keep class io.flutter.view.** { *; }
-keep class io.flutter.** { *; }
-keep class io.flutter.plugins.** { *; }
-keep public class * extends io.flutter.embedding.engine.plugins.FlutterPlugin { *; }
-dontwarn io.flutter.embedding.**

-keepclasseswithmembernames,includedescriptorclasses class * {
    native <methods>;
}
-keepclassmembers,allowoptimization class * {
    native <methods>;
}
-keep class frb.** { *; }
-keep class com.cjycode.** { *; }

-keep class org.xmlpull.v1.** { *; }
-keep class dev.fluttercommunity.plus.share.** { *; }
-dontwarn org.xmlpull.v1.**
-dontwarn dev.fluttercommunity.plus.share.**

-keep class com.google.mlkit.** { *; }
-keep class com.google.android.gms.internal.mlkit_vision_barcode.** { *; }
-keep class androidx.camera.** { *; }
-dontwarn com.google.mlkit.**
-dontwarn androidx.camera.**

-keep class androidx.lifecycle.DefaultLifecycleObserver { *; }
-keep class androidx.lifecycle.** { *; }
-keep class com.mr.flutter.plugin.filepicker.** { *; }

-keep class androidx.biometric.** { *; }
-dontwarn androidx.biometric.**

-keep class com.tekartik.sqflite.** { *; }
-keep class androidx.core.provider.** { *; }
-dontwarn com.tekartik.sqflite.**

# ── Android SDK 37 + R8 hardening for native crypto / KeyStore ──────────────
# flutter_secure_storage delegates to AndroidKeyStore via EncryptedSharedPreferences;
# R8 must not strip its bridge or the platform KeyStore provider.
-keep class com.it_nomads.fluttersecurestorage.** { *; }
-keep class com.baseflow.flutter.plugin.** { *; }
-keep class androidx.security.crypto.** { *; }
-keep class android.security.keystore.** { *; }
-keep class javax.crypto.** { *; }
-keep class java.security.** { *; }
-dontwarn android.security.keystore.**
-dontwarn androidx.security.crypto.**
-dontwarn javax.crypto.**

# ── Flutter Rust Bridge (FRB) JNI ──────────────────────────────────────────
# FRB generates JNI entry points via `frb_generated.dart` / `frb_generated.rs`.
# Stripping these symbols breaks release FFI even with `suppressUnsupportedCompileSdk`.
-keep class frb.** { *; }
-keep class com.ghost.ghost_sovereign.** { *; }
-keepclasseswithmembers class * {
    native <methods>;
}
-keepclasseswithmembernames class * {
    native <methods>;
}
-dontwarn frb.**

# ── WebRTC / hardware codec ────────────────────────────────────────────────
-keep class org.webrtc.** { *; }
-keep class com.cloudwebrtc.webrtc.** { *; }
-keep class com.cloudwebrtc.webrtc.** { *; }
-dontwarn org.webrtc.**
-dontwarn com.cloudwebrtc.webrtc.**

-keepattributes *Annotation*, Signature, InnerClasses, EnclosingMethod
