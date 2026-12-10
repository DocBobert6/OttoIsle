# Otto Isle

Otto Isle turns your camera cutout into a live island — a small, pure-black pill that sits over the punch-hole and shows what matters at a glance: music, timers, calls, navigation, and notifications. When nothing is happening, it disappears into the cutout.

## What it does

- **The island** — a black pill exactly over the camera cutout. It never covers your clock, battery, or home-screen widgets.
- **Onboarding** — plain-language setup for the three permissions the island needs, each explained before you grant it.
- **Diagnostics** — in debug builds, a screen showing the cutout, the island state, and the permission states.

## Install

Download the APK from [GitHub Releases](../../releases) and install it on your phone. No account, no server, no ads, no analytics.

## Permissions

Otto Isle asks for three things, and only those three:

- **Display over other apps** — so the island can be drawn over your home screen and other apps.
- **Notification access** — so the island can show a short preview when a message arrives.
- **Accessibility** — the island is drawn by the accessibility service, which is the only way an app can draw over the status bar and lock screen. It never reads what is on your screen; it only draws the pill and feels for taps on it.

It also asks to ignore battery optimisation, so the island stays alive after a restart.

Typography: Satoshi by Indian Type Foundry, used under the ITF Free Font License — fontshare.com
