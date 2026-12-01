# Keep Coda Android Activity, Wry/Tauri generated JNI bridge classes, and plugin classes
-keep class com.coda.mobile.MainActivity { *; }
-keep class com.coda.mobile.TauriActivity { *; }
-keep class com.coda.mobile.WryActivity { *; }
-keep class com.coda.mobile.WryLifecycleObserver { *; }
-keep class com.coda.mobile.Rust* { *; }
-keep class com.coda.mobile.Ipc* { *; }
-keep class com.coda.mobile.Logger* { *; }
-keep class com.coda.mobile.PermissionHelper* { *; }

# Keep Coda Tauri mobile plugin, foreground service, vault, payload helper, and invoke args
-keep class com.coda.mobile.tauri.mobilePlugin { *; }
-keep class com.coda.mobile.tauri.mobilePlugin$* { *; }
-keep class com.coda.mobile.tauri.mobileService { *; }
-keep class com.coda.mobile.tauri.mobileService$* { *; }
-keep class com.coda.mobile.tauri.mobileVault { *; }
-keep class com.coda.mobile.tauri.mobilePayload { *; }
-keep class com.coda.mobile.tauri.*Args { *; }
-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }

# Keep Tauri runtime reflection and annotations
-keep class app.tauri.** { *; }
-keep @app.tauri.annotation.TauriPlugin class * { *; }
-keep @app.tauri.annotation.InvokeArg class * { *; }
-keepclassmembers class * {
  @app.tauri.annotation.Command *;
  @app.tauri.annotation.ActivityCallback *;
  @app.tauri.annotation.PermissionCallback *;
  @app.tauri.JniMethod *;
}

# Keep WebView @JavascriptInterface bridges (e.g. window.codaNative)
-keepattributes *Annotation*
-keepclassmembers class * {
  @android.webkit.JavascriptInterface <methods>;
}

# Keep native JNI entry points
-keepclasseswithmembernames class * {
  native <methods>;
}
