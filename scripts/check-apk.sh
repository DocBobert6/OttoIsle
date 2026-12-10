#!/usr/bin/env bash
# Otto Isle Build 1 APK gates, run in CI after assembleDebug (and on the
# release APK by hand when needed). Usage: check-apk.sh <apk-path>
# Fails loudly on any missing proof:
#   1. The merged manifest declares SYSTEM_ALERT_WINDOW,
#      FOREGROUND_SERVICE, and FOREGROUND_SERVICE_SPECIAL_USE.
#   2. Rust .so (libandroid_compat.so) present for arm64-v8a and x86_64.
#   2b. JNA dispatch .so present for arm64-v8a and x86_64 (the P0 lesson:
#       JNA must be the @aar, not the plain jar, or the app crashes on
#       launch on a real device).
#   3. Each .so entry sits at a 16 KB-aligned offset inside the APK (so it
#      can be mmap'd directly) — checked from zipalign's per-entry output.
#      NOTE: `zipalign -c 16384` on the whole APK is NOT the requirement and
#      always fails: dex files and resources are only 4-byte aligned by
#      design. The Play 16 KB rule is about native libs only.
#   4. UniFFI evidence: the .so exports the isle_core_version FFI symbol,
#      and some classes*.dex references the generated isleCoreVersion method.
#      NOTE: the build may be multidex, so the reference may live in any
#      dex file — check them all, not just the first.
#   5. The .so's LOAD segments are 16 KB aligned (readelf).
#   6. Manifest -> dex: every android:name in the merged manifest that
#      names an app.otto.isle class (application, activities, services,
#      receivers, providers) resolves to a class in the APK dex files.
#      (The Rosie S4.1 crash: a manifest named a class that did not exist,
#      so the app died before anything drew.)
set -euo pipefail

APK="${1:?usage: check-apk.sh <apk-path>}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

[ -n "${ANDROID_HOME:-}" ] || fail "ANDROID_HOME is not set"
AAPT2="$(ls "$ANDROID_HOME"/build-tools/*/aapt2 2>/dev/null | sort -V | tail -1)"
[ -n "$AAPT2" ] || fail "aapt2 not found under \$ANDROID_HOME/build-tools"

echo "== 1. Overlay + foreground-service permissions in merged manifest =="
BADGING="$("$AAPT2" dump badging "$APK")"
for perm in SYSTEM_ALERT_WINDOW FOREGROUND_SERVICE FOREGROUND_SERVICE_SPECIAL_USE; do
  # NOTE: plain `grep` (no -q) — with `pipefail`, `grep -q` exits early on a
  # match, the producer then dies on SIGPIPE, and the pipeline spuriously
  # fails.
  echo "$BADGING" | grep "uses-permission: name='android.permission.$perm'" > /dev/null \
    || fail "android.permission.$perm missing from merged manifest"
  echo "ok: android.permission.$perm declared"
done

echo "== 2. Rust .so present per ABI =="
for abi in arm64-v8a x86_64; do
  unzip -l "$APK" | grep "lib/$abi/libandroid_compat.so" > /dev/null \
    || fail "lib/$abi/libandroid_compat.so missing from APK"
  echo "ok: lib/$abi/libandroid_compat.so"
done

echo "== 2b. JNA dispatch .so present per ABI =="
for abi in arm64-v8a x86_64; do
  unzip -l "$APK" | grep "lib/$abi/libjnidispatch.so" > /dev/null \
    || fail "lib/$abi/libjnidispatch.so missing from APK — JNA must be the @aar, not the plain jar"
  echo "ok: lib/$abi/libjnidispatch.so"
done

echo "== 3. Native libs 16 KB aligned inside the APK =="
ZIPALIGN="$(ls "$ANDROID_HOME"/build-tools/*/zipalign 2>/dev/null | sort -V | tail -1)"
[ -n "$ZIPALIGN" ] || fail "zipalign not found under \$ANDROID_HOME/build-tools"
# Whole-APK check exits non-zero on dex/resources (4-byte aligned by design);
# ignore its exit code and judge only the .so lines.
"$ZIPALIGN" -c -v 16384 "$APK" >"$WORK/zipalign.log" 2>&1 || true
SO_LINES="$(grep '\.so ' "$WORK/zipalign.log" || true)"
[ -n "$SO_LINES" ] || fail "no .so entries in zipalign output"
BAD_SO="$(echo "$SO_LINES" | grep -v '(OK)' || true)"
[ -z "$BAD_SO" ] || { echo "$SO_LINES"; fail "misaligned .so in APK: $BAD_SO"; }
echo "$SO_LINES" | sed 's/^/  /'
echo "ok: all .so entries 16 KB aligned in the APK"

echo "== 4. UniFFI evidence =="
unzip -o -q "$APK" 'lib/arm64-v8a/libandroid_compat.so' 'classes*.dex' -d "$WORK"
SO="$WORK/lib/arm64-v8a/libandroid_compat.so"
# Exported FFI symbol for the version function (UniFFI scaffolding).
if command -v llvm-readelf >/dev/null; then READELF=llvm-readelf; else READELF=readelf; fi
"$READELF" -sW --dyn-syms "$SO" 2>/dev/null | grep 'isle_core_version' > /dev/null \
  || fail "no isle_core_version symbol in libandroid_compat.so"
echo "ok: libandroid_compat.so exports an isle_core_version FFI symbol"
FOUND_DEX=""
for dex in "$WORK"/classes*.dex; do
  if strings "$dex" | grep 'isleCoreVersion' > /dev/null; then FOUND_DEX="$dex"; break; fi
done
[ -n "$FOUND_DEX" ] || fail "no classes*.dex references isleCoreVersion"
echo "ok: $(basename "$FOUND_DEX") references isleCoreVersion"

echo "== 5. .so LOAD segments 16 KB aligned =="
LOAD_ALIGNS="$("$READELF" -lW "$SO" | awk '/^  LOAD/ {print $NF}')"
[ -n "$LOAD_ALIGNS" ] || fail "no LOAD segments found"
BAD="$(echo "$LOAD_ALIGNS" | grep -v '^0x4000$' || true)"
[ -z "$BAD" ] || fail "LOAD segment alignment not 0x4000: $BAD"
echo "ok: all LOAD segments aligned to 0x4000 (16 KB)"

echo "== 6. Manifest components resolve in dex =="
# aapt2 xmltree prints android:name as:
#   A: android:name(0x01010003)="app.otto.isle.IsleApplication" (Raw: "...")
# Collect every such value that names one of our classes (relative ".Foo"
# or fully qualified "app.otto.isle.Foo"), then check its dex descriptor.
NAMES="$("$AAPT2" dump xmltree --file AndroidManifest.xml "$APK" \
  | awk '/^[[:space:]]*E: (application|activity|activity-alias|service|receiver|provider)( |$)/ { in_component = 1; next } /^[[:space:]]*E: / { in_component = 0; next } in_component && /android:name/ { line = $0; i = index(line, "=\""); if (i > 0) { rest = substr(line, i + 2); j = index(rest, "\""); if (j > 0) print substr(rest, 1, j - 1) } }' \
  | grep -E '^(\.|app\.otto\.isle\.)' \
  | sort -u || true)"
[ -n "$NAMES" ] || fail "no app.otto.isle android:name values found in merged manifest"
echo "$NAMES" | while read -r name; do
  case "$name" in
    .*) fq="app.otto.isle.${name#.}" ;;
    *)  fq="$name" ;;
  esac
  descriptor="L$(echo "$fq" | tr '.' '/');"
  found=""
  for dex in "$WORK"/classes*.dex; do
    if strings "$dex" | grep -F "$descriptor" > /dev/null; then found="$dex"; break; fi
  done
  [ -n "$found" ] || fail "manifest class $name ($descriptor) not found in any classes*.dex"
  echo "ok: $name resolves in $(basename "$found")"
done

echo "ALL OTTO ISLE APK GATES PASSED"
