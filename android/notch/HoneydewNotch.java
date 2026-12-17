package dev.daijro.honeydew;

import java.lang.reflect.Field;
import java.lang.reflect.Method;

/**
 * The display cutout, for Settings' "Full screen (notch)": reached by reflection so that this class holds no Android type
 * and builds against a plain JDK, shipping as its own dex (the app's own dex is not rebuilt).
 *
 * <p>{@link #fillScreen} lets the window be laid out into the cutout, so the app covers the whole screen; the app itself
 * then insets its content by {@link #cutoutInsets} when the notch is to be kept clear.
 */
public final class HoneydewNotch {
    private HoneydewNotch() {}

    /** The window may use the whole screen, the cutout included. Posted to the Activity's UI thread. Silent on failure. */
    public static void fillScreen(final Object activity) {
        if (activity == null) return;
        post(activity, new Runnable() {
            @Override
            public void run() {
                try {
                    Object window = method(activity.getClass(), "getWindow", 0).invoke(activity);
                    if (window == null) return;
                    Class<?> windowClass = window.getClass();
                    Object params = method(windowClass, "getAttributes", 0).invoke(window);
                    if (params == null) return;
                    Class<?> paramsClass = params.getClass();
                    Field mode = paramsClass.getField("layoutInDisplayCutoutMode");
                    int wanted = constant(paramsClass, "LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS", -1);
                    if (wanted < 0) {
                        wanted = constant(paramsClass, "LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES", -1);
                    }
                    // Before API 28 there are no cutout modes, and no notches to fill.
                    if (wanted < 0) return;
                    mode.setInt(params, wanted);
                    method(windowClass, "setAttributes", 1).invoke(window, params);
                } catch (Throwable ignored) {
                    // A window that will not change: the app keeps the layout it has.
                }
            }
        });
    }

    /**
     * The cutout's insets in physical pixels as {top, left, right, bottom} of a `width` × `height` window: worked out
     * from the cutout's own bounding rectangles, which sit in the window's coordinates, so it does not matter which edge
     * the notch is on or how the screen is rotated. Zeros without a cutout (or where it cannot be read).
     */
    public static int[] cutoutInsets(Object activity, int width, int height) {
        try {
            Object cutout = displayCutout(activity);
            if (cutout == null) return new int[4];
            Object rects = method(cutout.getClass(), "getBoundingRects", 0).invoke(cutout);
            if (!(rects instanceof java.util.List)) return safeInsets(activity);
            int top = 0, left = 0, right = 0, bottom = 0;
            for (Object rect : (java.util.List<?>) rects) {
                if (rect == null) continue;
                int l = field(rect, "left"), t = field(rect, "top");
                int r = field(rect, "right"), b = field(rect, "bottom");
                // Which edge it is: the one it is flush with, by how deep it reaches in. A left-side notch spans the
                // whole height, so "flush with the top" alone would also match it; it is half the window deep at most,
                // and that is the tell.
                if (l <= 0 && r <= width / 2) left = Math.max(left, r);
                if (t <= 0 && b <= height / 2) top = Math.max(top, b);
                if (r >= width && l >= width / 2) right = Math.max(right, width - l);
                if (b >= height && t >= height / 2) bottom = Math.max(bottom, height - t);
            }
            return new int[] {top, left, right, bottom};
        } catch (Throwable ignored) {
            return new int[4];
        }
    }

    /// The window's `DisplayCutout`, or null where the platform has none.
    private static Object displayCutout(Object activity) {
        try {
            Object window = method(activity.getClass(), "getWindow", 0).invoke(activity);
            if (window == null) return null;
            Object decor = method(window.getClass(), "getDecorView", 0).invoke(window);
            if (decor == null) return null;
            Object insets = method(decor.getClass(), "getRootWindowInsets", 0).invoke(decor);
            if (insets == null) return null;
            return method(insets.getClass(), "getDisplayCutout", 0).invoke(insets);
        } catch (Throwable t) {
            return null;
        }
    }

    /// The fallback where the bounding rectangles are unknown: the cutout's own `getSafeInset*`, which some platforms
    /// report in the un-rotated frame (the reason it is not the first choice).
    private static int[] safeInsets(Object activity) {
        try {
            Object cutout = displayCutout(activity);
            if (cutout == null) return new int[4];
            return new int[] {
                intOf(cutout, "getSafeInsetTop", 0),
                intOf(cutout, "getSafeInsetLeft", 0),
                intOf(cutout, "getSafeInsetRight", 0),
                intOf(cutout, "getSafeInsetBottom", 0)
            };
        } catch (Throwable t) {
            return new int[4];
        }
    }

    private static int intOf(Object target, String name, int fallback) {
        try {
            Object result = method(target.getClass(), name, 0).invoke(target);
            return result instanceof Integer ? (Integer) result : fallback;
        } catch (Throwable t) {
            return fallback;
        }
    }

    private static void post(Object activity, Runnable runnable) {
        try {
            Method runOnUiThread = method(activity.getClass(), "runOnUiThread", 1);
            if (runOnUiThread != null) runOnUiThread.invoke(activity, runnable);
        } catch (Throwable ignored) {
            // Nothing to post to: the caller keeps its current layout.
        }
    }

    private static Method method(Class<?> type, String name, int parameters) {
        for (Method candidate : type.getMethods()) {
            if (candidate.getName().equals(name)
                    && candidate.getParameterTypes().length == parameters) {
                return candidate;
            }
        }
        return null;
    }

    private static int constant(Class<?> type, String name, int fallback) {
        try {
            return type.getField(name).getInt(null);
        } catch (Throwable t) {
            return fallback;
        }
    }

    private static int field(Object target, String name) {
        try {
            Field field = target.getClass().getField(name);
            return field.getInt(target);
        } catch (Throwable t) {
            return 0;
        }
    }
}
