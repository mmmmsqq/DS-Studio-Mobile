package com.rmsl.juce;

/**
 * JUCE's Android entry point. The plugin's JUCE native library registers this method's native implementation in
 * its JNI_OnLoad (which runs when the library is loaded with System.load), so the app needs this class in its own
 * dex (the JUCE classes the plugin itself uses are loaded through the plugin package's class loader). Unlike JUCE's
 * generated Java.java this class loads no library in its static initializer.
 */
public class Java {
    public static native void initialiseJUCE(android.content.Context appContext);
}
