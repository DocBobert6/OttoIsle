package app.otto.isle

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import app.otto.isle.core.IslePillGeometry
import app.otto.isle.core.islePillGeometryDecode
import app.otto.isle.core.islePillGeometryEncode

/**
 * Persistent Settings storage (Build 3): one SharedPreferences file,
 * "isle_settings", holding the manual pill geometry and the setup flag.
 *
 * The pill geometry is stored as a single encoded string ([IslePillGeometry]
 * through [islePillGeometryEncode] / [islePillGeometryDecode]); the Rust
 * core owns the encoding, Kotlin only stores the string. No geometry
 * stored means automatic: width/height from the cutout, no offsets.
 *
 * The setup flag records that overlay permission AND the accessibility
 * service were both granted at the same time. It is set by [MainActivity]
 * and NEVER cleared by a later revocation — a revoked grant is shown in
 * Settings instead of re-running the whole onboarding.
 *
 * Every read and write is guarded: SharedPreferences or native failures
 * are logged and fall back to the automatic geometry / incomplete setup
 * instead of escaping — Settings must never crash the app.
 */
object IsleSettingsStore {

    private const val TAG = "IsleSettingsStore"
    private const val PREFS_NAME = "isle_settings"

    /** Key of the encoded pill geometry; watched by the overlay controller. */
    internal const val KEY_GEOMETRY = "pill_geometry"

    private const val KEY_SETUP_COMPLETE = "setup_complete"

    /** The automatic geometry: width/height from the cutout, no offsets. */
    fun defaultGeometry(): IslePillGeometry =
        IslePillGeometry(widthDp = null, heightDp = null, offsetXDp = 0f, offsetYDp = 0f)

    /** The "isle_settings" preferences, for the overlay controller's listener. */
    fun sharedPreferences(context: Context): SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    /**
     * The stored manual pill geometry, or the automatic geometry when
     * nothing is stored or the stored value cannot be decoded.
     */
    fun loadGeometry(context: Context): IslePillGeometry {
        val encoded = try {
            sharedPreferences(context).getString(KEY_GEOMETRY, null)
        } catch (e: Throwable) {
            Log.w(TAG, "Stored geometry unreadable; using the automatic geometry", e)
            return defaultGeometry()
        } ?: return defaultGeometry()
        return try {
            islePillGeometryDecode(encoded)
        } catch (e: Throwable) {
            Log.w(TAG, "Stored geometry undecodable; using the automatic geometry", e)
            defaultGeometry()
        }
    }

    /** Stores a manual pill geometry, encoded by the Rust core. */
    fun saveGeometry(context: Context, geometry: IslePillGeometry) {
        val encoded = try {
            islePillGeometryEncode(geometry)
        } catch (e: Throwable) {
            Log.w(TAG, "Geometry could not be encoded; not saved", e)
            return
        }
        try {
            sharedPreferences(context).edit().putString(KEY_GEOMETRY, encoded).apply()
        } catch (e: Throwable) {
            Log.w(TAG, "Geometry could not be saved", e)
        }
    }

    /** Removes the stored geometry: the pill goes back to automatic. */
    fun clearGeometry(context: Context) {
        try {
            sharedPreferences(context).edit().remove(KEY_GEOMETRY).apply()
        } catch (e: Throwable) {
            Log.w(TAG, "Geometry could not be cleared", e)
        }
    }

    /** True once overlay permission AND the accessibility service were both granted. */
    fun isSetupComplete(context: Context): Boolean {
        return try {
            sharedPreferences(context).getBoolean(KEY_SETUP_COMPLETE, false)
        } catch (e: Throwable) {
            Log.w(TAG, "Setup flag unreadable; treating setup as incomplete", e)
            false
        }
    }

    /**
     * Marks setup complete. Never cleared afterwards: a later revocation
     * is shown in Settings, it never re-runs the onboarding.
     */
    fun markSetupComplete(context: Context) {
        try {
            sharedPreferences(context).edit().putBoolean(KEY_SETUP_COMPLETE, true).apply()
        } catch (e: Throwable) {
            Log.w(TAG, "Setup flag could not be saved", e)
        }
    }
}
