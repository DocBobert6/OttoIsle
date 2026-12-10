package app.otto.isle

import android.app.Application

/**
 * Registered in the manifest (android:name=".IsleApplication") so the app
 * has a named Application class that check-apk.sh can resolve in the dex.
 * Build 1 keeps it empty: no crash capture, no init work — the island is
 * started by the accessibility service, not by the Application.
 */
class IsleApplication : Application()
