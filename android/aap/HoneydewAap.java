package dev.daijro.honeydew;

import android.content.Context;

/**
 * The Android side of AAP (Audio Plugins For Android) hosting: loads aap-core's native library and
 * hands the application context to it. The AAP plugin services (other apps) are bound by aap-core's
 * own Kotlin helper classes (shipped in the app's dex), which back the native host API.
 *
 * Called once at startup from the Rust host; returns null on success or an error message.
 */
public final class HoneydewAap {
    private HoneydewAap() {}

    public static String init(Context context) {
        if (context == null) return "no context";
        if (android.os.Build.VERSION.SDK_INT < 29) return "Android 10 (API 29) or later is required for AAP";
        for (String lib : new String[] { "androidaudioplugin", "aapbridge" }) {
            try {
                System.loadLibrary(lib);
            } catch (Throwable t) {
                return "loadLibrary(" + lib + "): " + t;
            }
        }
        try {
            Context app = context.getApplicationContext();
            org.androidaudioplugin.AudioPluginNatives.initializeAAPJni(app != null ? app : context);
        } catch (Throwable t) {
            return "initializeAAPJni: " + t;
        }
        return null;
    }

    private static String stack(Throwable t) {
        java.io.StringWriter sw = new java.io.StringWriter();
        t.printStackTrace(new java.io.PrintWriter(sw));
        return sw.toString();
    }

    /**
     * Prepares the in-process hosting of an installed AAP plugin (the way FCL/ZL2 load a renderer APK's
     * native library): returns the plugin's native library path, its directory (for preloading the other
     * .so files) and the AAP factory entry point. Extracts the libraries from the plugin's APK into our
     * data dir when the plugin has no extracted nativeLibraryDir.
     * Result: "OK\npkg=...\nlibName=...\nentry=...\nlibDir=...\nlibPath=..." or "ERR ...".
     */
    public static String prepareLocal(Context context, String pluginId) {
        try {
            Context app = context.getApplicationContext();
            if (app == null) app = context;
            android.content.pm.PackageManager pm = app.getPackageManager();
            android.content.Intent q = new android.content.Intent("org.androidaudioplugin.AudioPluginService.V4");
            java.util.List<android.content.pm.ResolveInfo> list =
                    pm.queryIntentServices(q, android.content.pm.PackageManager.GET_META_DATA);
            for (android.content.pm.ResolveInfo ri : list) {
                android.content.pm.ServiceInfo si = ri.serviceInfo;
                if (si == null) continue;
                org.androidaudioplugin.PluginServiceInformation psi = null;
                try {
                    psi = org.androidaudioplugin.hosting.AudioPluginHostHelper
                            .createAudioPluginServiceInformation(app, si);
                } catch (Throwable t) {
                    psi = null;
                }
                if (psi == null) continue;
                for (org.androidaudioplugin.PluginInformation pi : psi.getPlugins()) {
                    if (!pluginId.equals(pi.getPluginId())) continue;
                    String pkg = pi.getPackageName();
                    String libname = pi.getSharedLibraryName();
                    String entry = pi.getLibraryEntryPoint();
                    if (libname == null || libname.isEmpty())
                        return "ERR no shared library name for " + pluginId;
                    android.content.pm.ApplicationInfo ai = pm.getApplicationInfo(pkg, 0);
                    String abi = android.os.Build.SUPPORTED_ABIS[0];
                    String dir;
                    String path;
                    int extracted = 0;
                    java.io.File nat = new java.io.File(ai.nativeLibraryDir, libname);
                    if (nat.isFile()) {
                        dir = ai.nativeLibraryDir;
                        path = nat.getAbsolutePath();
                    } else {
                        // The libraries may live in a split APK (Play app bundles): split_config.arm64_v8a.apk.
                        java.io.File out = new java.io.File(app.getFilesDir(), "aap/" + pkg);
                        out.mkdirs();
                        String prefix = "lib/" + abi + "/";
                        java.util.LinkedHashSet<String> apks = new java.util.LinkedHashSet<String>();
                        apks.add(ai.sourceDir);
                        if (ai.splitSourceDirs != null) {
                            for (String a : ai.splitSourceDirs) apks.add(a);
                        }
                        if (ai.splitPublicSourceDirs != null) {
                            for (String a : ai.splitPublicSourceDirs) apks.add(a);
                        }
                        java.util.HashSet<String> done = new java.util.HashSet<String>();
                        for (String apk : apks) {
                            try {
                                java.util.zip.ZipFile zf = new java.util.zip.ZipFile(apk);
                                try {
                                    java.util.Enumeration<? extends java.util.zip.ZipEntry> en = zf.entries();
                                    while (en.hasMoreElements()) {
                                        java.util.zip.ZipEntry e = en.nextElement();
                                        String nm = e.getName();
                                        if (!nm.startsWith(prefix) || !nm.endsWith(".so")) continue;
                                        String base = nm.substring(prefix.length());
                                        if (base.indexOf('/') >= 0) continue;
                                        if (!done.add(base)) continue;
                                        java.io.File dst = new java.io.File(out, base);
                                        java.io.InputStream in = zf.getInputStream(e);
                                        java.io.FileOutputStream fo = new java.io.FileOutputStream(dst);
                                        try {
                                            byte[] buf = new byte[65536];
                                            int r;
                                            while ((r = in.read(buf)) > 0) fo.write(buf, 0, r);
                                        } finally {
                                            fo.close();
                                            in.close();
                                        }
                                        dst.setExecutable(true, false);
                                        extracted++;
                                    }
                                } finally {
                                    zf.close();
                                }
                            } catch (Throwable t) {
                                // unreadable split: skip and try the next APK
                            }
                        }
                        dir = out.getAbsolutePath();
                        path = new java.io.File(out, libname).getAbsolutePath();
                    }
                    return "OK\npkg=" + pkg + "\nlibName=" + libname
                            + "\nentry=" + (entry == null ? "" : entry)
                            + "\nlibDir=" + dir + "\nlibPath=" + path;
                }
            }
            return "ERR plugin not found in AAP metadata: " + pluginId;
        } catch (Throwable t) {
            return "ERR " + t + "\n" + stack(t);
        }
    }

    /**
     * Initializes the plugin's JUCE runtime in our process, the way the plugin app's JuceAppInitializer does:
     * System.load() runs the native library's JNI_OnLoad (which binds com.rmsl.juce.Java.initialiseJUCE for this
     * library), then initialiseJUCE() is called with a context whose class loader has the plugin's JUCE Java
     * classes. Returns null on success, or the error text.
     */
    public static String initJuce(final Context context, final String pkg, final String libPath) {
        // JUCE creates its message queue with `new android.os.Handler()` on the calling thread, so it must run on
        // a thread with a Looper: the Java main thread (as the plugin app's JuceAppInitializer does).
        final android.os.Handler mainHandler = new android.os.Handler(android.os.Looper.getMainLooper());
        final java.util.concurrent.CountDownLatch latch = new java.util.concurrent.CountDownLatch(1);
        final String[] err = { null };
        boolean posted = mainHandler.post(new Runnable() {
            @Override public void run() {
                try {
                    System.load(libPath);
                    Context pluginContext = context.createPackageContext(pkg, 0x1 | 0x2); // INCLUDE_CODE | IGNORE_SECURITY
                    final ClassLoader pluginLoader = pluginContext.getClassLoader();
                    final ClassLoader appLoader = context.getClassLoader();
                    final ClassLoader dual = new ClassLoader(null) {
                        @Override protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
                            try {
                                Class<?> c = pluginLoader.loadClass(name);
                                if (resolve) resolveClass(c);
                                return c;
                            } catch (ClassNotFoundException e) {
                                return appLoader.loadClass(name);
                            }
                        }
                    };
                    android.content.ContextWrapper wrapper = new android.content.ContextWrapper(context) {
                        @Override public ClassLoader getClassLoader() { return dual; }
                    };
                    com.rmsl.juce.Java.initialiseJUCE(wrapper);
                } catch (Throwable t) {
                    err[0] = t + "\n" + stack(t);
                } finally {
                    latch.countDown();
                }
            }
        });
        if (!posted) return "post to main thread failed";
        try {
            if (!latch.await(20, java.util.concurrent.TimeUnit.SECONDS)) return "initJuce timed out on main thread";
        } catch (InterruptedException ie) {
            return "initJuce interrupted";
        }
        return err[0];
    }

    /**
     * Wakes the plugin app up (its process must be running for the system to allow binding its
     * AudioPluginService on devices that block the bind otherwise, e.g. Xiaomi HyperOS), then brings DS Studio
     * back to the foreground. The plugin app's launcher activity is started briefly. Returns null or the error.
     */
    public static String wakePlugin(final Context context, final String pkg) {
        try {
            Context app = context.getApplicationContext();
            if (app == null) app = context;
            android.content.pm.PackageManager pm = app.getPackageManager();
            android.content.Intent launch = pm.getLaunchIntentForPackage(pkg);
            if (launch == null) return "no launcher activity for " + pkg;
            launch.addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK);
            app.startActivity(launch);
            try {
                Thread.sleep(1800);
            } catch (InterruptedException ie) {
                // continue
            }
            android.content.Intent self = pm.getLaunchIntentForPackage(app.getPackageName());
            if (self != null) {
                self.addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK | android.content.Intent.FLAG_ACTIVITY_SINGLE_TOP);
                try {
                    app.startActivity(self);
                } catch (Throwable t) {
                    // ignore: stay where we are
                }
            }
            try {
                Thread.sleep(600);
            } catch (InterruptedException ie) {
                // continue
            }
            return null;
        } catch (Throwable t) {
            return t + "\n" + stack(t);
        }
    }
}
