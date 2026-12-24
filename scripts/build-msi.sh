#!/usr/bin/env bash
# Build a per-user MSI from a staged Windows package folder. The app's
# own msi.sh sets who it is and calls this:
#   apps/ghalbol/scripts/msi.sh [prod|dev]   -> dist/Ghal Bol[ Dev]-<ver>.msi
# Required from the caller (no default app — a missing one must fail):
#   GHALBOL_APP_DIR, GHALBOL_MSI_NAME, GHALBOL_BIN_NAME,
#   GHALBOL_MSI_UPGRADE_CODE, GHALBOL_MSI_DEV_UPGRADE_CODE (never change them:
#   upgrades find the installed app by these),
#   GHALBOL_MSI_PKG_PROD, GHALBOL_MSI_PKG_DEV, GHALBOL_MSI_PACKAGE_PROD.
# The licence page is the app's own scripts/License.rtf.
# The Windows package is always rebuilt first, so the MSI is never stale.
#
# The MSI installs to %LOCALAPPDATA%\Programs\<Label>\ (no admin), adds
# Start Menu + Desktop shortcuts, best-effort taskbar pin, ghalbol://,
# sign-in autostart, and shows a Finish checkbox to launch the app (never
# starts before Finish). Appears in Settings -> Apps for uninstall. A full
# uninstall asks whether to delete identity / contacts / chats under
# %LOCALAPPDATA%\com.ghalbol\data (prod never wipes the debug subfolder).
# Upgrades never ask and always keep data. Uses wixl (msitools). If missing,
# a pinned copy is downloaded to the user cache (Arch package mirrors).
# Override with WIXL=/path/to/wixl.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

need() { [[ -n "${!1:-}" ]] || { echo "build-msi.sh: $1 not set — run the app's scripts/msi.sh" >&2; exit 1; }; }
for v in GHALBOL_APP_DIR GHALBOL_MSI_NAME GHALBOL_BIN_NAME GHALBOL_MSI_UPGRADE_CODE \
  GHALBOL_MSI_DEV_UPGRADE_CODE GHALBOL_MSI_PKG_PROD GHALBOL_MSI_PKG_DEV GHALBOL_MSI_PACKAGE_PROD; do
  need "$v"
done
APP_DIR="$GHALBOL_APP_DIR"
MSI_NAME="$GHALBOL_MSI_NAME"
MANUFACTURER="GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED"

FLAVOR="${1:-prod}"
case "$FLAVOR" in
  prod)
    PKG="$GHALBOL_MSI_PKG_PROD"
    UPGRADE_CODE="$GHALBOL_MSI_UPGRADE_CODE"
    OUT_NAME="$MSI_NAME"
    ;;
  dev)
    PKG="$GHALBOL_MSI_PKG_DEV"
    UPGRADE_CODE="$GHALBOL_MSI_DEV_UPGRADE_CODE"
    OUT_NAME="${MSI_NAME} Dev"
    ;;
  *) echo "usage: $0 [prod|dev]" >&2; exit 1;;
esac

# Always rebuild the Windows package first (cargo is incremental - cheap
# when nothing changed) so the MSI never ships a stale exe or resources.
case "$FLAVOR" in
  prod) "$GHALBOL_MSI_PACKAGE_PROD" ;;
  dev)
    if [[ -n "${GHALBOL_MSI_PACKAGE_DEV:-}" ]]; then
      "$GHALBOL_MSI_PACKAGE_DEV"
    else
      "$APP_DIR/scripts/windows-dev.sh"
    fi
    ;;
esac

manifest_get() {
  sed -n "s/^$1=//p" "$PKG/install-manifest.env" | head -1 | tr -d '"'
}
LABEL="$(manifest_get GHALBOL_APP_LABEL)"
[[ -n "$LABEL" ]] || { echo "install-manifest.env missing GHALBOL_APP_LABEL" >&2; exit 1; }
APP_ID="$(manifest_get GHALBOL_APP_ID)"
[[ -n "$APP_ID" ]] || { echo "install-manifest.env missing GHALBOL_APP_ID" >&2; exit 1; }
BIN="$(manifest_get BIN_NAME)"
[[ -n "$BIN" ]] || BIN="$GHALBOL_BIN_NAME"
if [[ "$FLAVOR" == "dev" && "$BIN" != *-dev ]]; then
  BIN="${GHALBOL_BIN_NAME}-dev"
fi

if [[ ! -f "$PKG/$BIN.exe" || ! -d "$PKG/ghalbol_app/resources/fonts" || ! -d "$PKG/makepad_widgets/resources" ]]; then
  echo "Windows package missing after build: $PKG (need $BIN.exe, ghalbol_app/resources, makepad_widgets/resources)" >&2
  exit 1
fi

# Per-flavor delete-data helper (app id / label / exe name substituted in).
sed -e "s/__APP_ID__/$APP_ID/g" -e "s/__APP_LABEL__/$LABEL/g" -e "s/__BIN_NAME__/$BIN/g" \
  "$ROOT/scripts/delete-local-data.ps1" >"$PKG/delete-local-data.ps1"
# Shared wipe prompt used by delete-local-data.ps1 (no placeholders).
cp -f "$ROOT/scripts/windows-wipe-prompt.ps1" "$PKG/windows-wipe-prompt.ps1"
# Uninstall prompt script (same substitution; JScript is all wixl supports).
sed -e "s/__APP_ID__/$APP_ID/g" -e "s/__APP_LABEL__/$LABEL/g" -e "s/__BIN_NAME__/$BIN/g" \
  "$ROOT/scripts/msi-uninstall-data.js" >"$PKG/msi-uninstall-data.js"
# Post-install: pin, ghalbol://, autostart; launch only from Finish checkbox.
sed -e "s/__APP_ID__/$APP_ID/g" -e "s/__APP_LABEL__/$LABEL/g" -e "s/__BIN_NAME__/$BIN/g" \
  "$ROOT/scripts/msi-post-install.js" >"$PKG/msi-post-install.js"
VER="$(sed -n '/^\[package\]/,/^\[/p' "$APP_DIR/Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)"
[[ -n "$VER" ]] || { echo "no version in $APP_DIR/Cargo.toml" >&2; exit 1; }

xml_escape() {
  sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g; s/"/\&quot;/g'
}

MANUFACTURER_ESC="$(printf '%s' "$MANUFACTURER" | xml_escape)"
LABEL_ESC="$(printf '%s' "$LABEL" | xml_escape)"

# --- generate the WiX source --------------------------------------------------
WXS="$PKG/package.wxs"
WXS_OPEN="$(mktemp "${TMPDIR:-/tmp}/ghalbol-package.wxs.XXXXXX")"
COMP_REFS_FILE="$(mktemp)"
trap 'rm -f "$COMP_REFS_FILE" "$WXS_OPEN"' EXIT
COUNTER=0
DIR_COUNTER=0

# emit_file <wxs-file-descriptor> <indent> <fs-path> [shortcut]
emit_file() {
  local indent="$2" fspath="$3" shortcut="${4:-}"
  COUNTER=$((COUNTER + 1))
  local cid="C$COUNTER" fid="F$COUNTER" name
  name="$(basename "$fspath")"
  {
    printf '%s<Component Id="%s" Guid="*">\n' "$indent" "$cid"
    printf '%s  <File Id="%s" Source="%s" Name="%s" KeyPath="yes"/>\n' \
      "$indent" "$fid" "$(printf '%s' "$fspath" | xml_escape)" "$(printf '%s' "$name" | xml_escape)"
    if [[ "$shortcut" == "2" ]]; then
      printf '%s  <Shortcut Id="DeleteDataShortcut" Directory="AppMenuFolder" Name="Delete local data" Target="[SystemFolder]WindowsPowerShell\\v1.0\\powershell.exe" Arguments="-NoProfile -ExecutionPolicy Bypass -File &quot;[INSTALLFOLDER]delete-local-data.ps1&quot;" WorkingDirectory="INSTALLFOLDER" Description="Delete %s local data"/>\n' \
        "$indent" "$LABEL_ESC"
    fi
    if [[ "$shortcut" == "1" ]]; then
      printf '%s  <Shortcut Id="AppShortcut" Directory="AppMenuFolder" Name="%s" Target="[INSTALLFOLDER]%s" WorkingDirectory="INSTALLFOLDER" Icon="AppIcon.ico" Description="%s"/>\n' \
        "$indent" "$LABEL_ESC" "$name" "$LABEL_ESC"
      printf '%s  <Shortcut Id="DesktopShortcut" Directory="DesktopFolder" Name="%s" Target="[INSTALLFOLDER]%s" WorkingDirectory="INSTALLFOLDER" Icon="AppIcon.ico" Description="%s"/>\n' \
        "$indent" "$LABEL_ESC" "$name" "$LABEL_ESC"
      printf '%s  <Shortcut Id="UninstallShortcut" Directory="AppMenuFolder" Name="Uninstall %s" Target="[SystemFolder]msiexec.exe" Arguments="/x [ProductCode]" Description="Uninstall %s"/>\n' \
        "$indent" "$LABEL_ESC" "$LABEL_ESC"
    fi
    printf '%s</Component>\n' "$indent"
  } >>"$WXS_OPEN"
  echo "            <ComponentRef Id=\"$cid\"/>" >>"$COMP_REFS_FILE"
}

# emit_tree <indent> <fs-dir> : Directory element wrapping the whole subtree
emit_tree() {
  local indent="$1" fsdir="$2" sub f
  while IFS= read -r -d '' sub; do
    DIR_COUNTER=$((DIR_COUNTER + 1))
    printf '%s<Directory Id="D%s" Name="%s">\n' "$indent" "$DIR_COUNTER" "$(basename "$sub" | xml_escape)" >>"$WXS_OPEN"
    emit_tree "$indent  " "$sub"
    printf '%s</Directory>\n' "$indent" >>"$WXS_OPEN"
  done < <(find "$fsdir" -mindepth 1 -maxdepth 1 -type d -print0 | sort -z)
  while IFS= read -r -d '' f; do
    emit_file "$WXS_OPEN" "$indent" "$f"
  done < <(find "$fsdir" -mindepth 1 -maxdepth 1 -type f -print0 | sort -z)
}

skip_top() {
  case "$1" in
    "$BIN.exe"|delete-local-data.ps1|windows-wipe-prompt.ps1|msi-post-install.js|msi-uninstall-data.js|\
    package.wxs|package.wxs.open|License.rtf|Setup.bat|Uninstall.bat|install.ps1|uninstall.ps1|install-manifest.env|\
    README.txt|desktop-ids.sh)
      return 0 ;;
  esac
  case "$1" in
    *.wxs|*.wxs.open|*.msi|*.wixpdb) return 0 ;;
  esac
  return 1
}

{
  printf '<?xml version="1.0" encoding="UTF-8"?>\n'
  printf '<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">\n'
  printf '  <Product Id="*" Name="%s" Language="1033" Version="%s" Manufacturer="%s" UpgradeCode="%s">\n' \
    "$LABEL_ESC" "$VER" "$MANUFACTURER_ESC" "$UPGRADE_CODE"
  printf '    <Package InstallerVersion="500" Compressed="yes" InstallScope="perUser" Description="%s installer" Manufacturer="%s"/>\n' \
    "$LABEL_ESC" "$MANUFACTURER_ESC"
  printf '    <MediaTemplate EmbedCab="yes"/>\n'
  printf '    <Property Id="ALLUSERS" Value="2"/>\n'
  printf '    <Property Id="MSIINSTALLPERUSER" Value="1"/>\n'
  # ARPNOMODIFY is defined by WixUI_Minimal - defining it again breaks wixl.
  printf '    <Property Id="ARPNOREPAIR" Value="1"/>\n'
  # AllowSameVersionUpgrades: Product Id="*" makes a new ProductCode every
  # rebuild while Version stays e.g. 0.1.0 — without this, Windows treats the
  # new MSI as a downgrade / missing source for the previous same-version
  # install. Keep local data; only replace the product registration.
  printf '    <MajorUpgrade AllowSameVersionUpgrades="yes" DowngradeErrorMessage="A newer version of %s is already installed."/>\n' "$LABEL_ESC"
  # Installer wizard (Welcome/License -> progress -> Finish). Without this the
  # MSI installs silently and the window just vanishes on completion.
  printf '    <UIRef Id="WixUI_Minimal"/>\n'
  # Finish page: optional "Launch <app>" (checked by default). Launch runs from
  # Finish only — never After InstallFinalize (that started the app early).
  # Publish lives in a Fragment below: wixl rejects <UI> as a Product child
  # ("unhandled child Product node UI").
  printf '    <Property Id="WIXUI_EXITDIALOGOPTIONALCHECKBOX" Value="1"/>\n'
  printf '    <Property Id="WIXUI_EXITDIALOGOPTIONALCHECKBOXTEXT" Value="Launch %s"/>\n' \
    "$LABEL_ESC"
  # Uninstall-only data prompt. Conditioned on a full uninstall that is not
  # an upgrade, Execute=immediate + Return=ignore and a fully guarded script:
  # it cannot run during install and cannot fail the uninstall.
  printf '    <Binary Id="UninstallDataJs" SourceFile="%s"/>\n' "$PKG/msi-uninstall-data.js"
  printf '    <CustomAction Id="PromptDeleteLocalData" BinaryKey="UninstallDataJs" JScriptCall="PromptDeleteLocalData" Execute="immediate" Return="ignore"/>\n'
  printf '    <Binary Id="PostInstallJs" SourceFile="%s"/>\n' "$PKG/msi-post-install.js"
  printf '    <CustomAction Id="PostInstallPin" BinaryKey="PostInstallJs" JScriptCall="PostInstallPin" Execute="immediate" Return="ignore"/>\n'
  printf '    <CustomAction Id="PostInstallLaunch" BinaryKey="PostInstallJs" JScriptCall="PostInstallLaunch" Execute="immediate" Return="ignore"/>\n'
  printf '    <InstallExecuteSequence>\n'
  printf '      <Custom Action="PromptDeleteLocalData" Before="RemoveFiles">REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE</Custom>\n'
  # After files + Start/Desktop shortcuts exist: pin, protocol, autostart.
  # Return=ignore so pin never fails setup. Launch is Finish-checkbox only.
  printf '      <Custom Action="PostInstallPin" After="InstallFinalize">NOT REMOVE AND UILevel &gt; 4</Custom>\n'
  printf '    </InstallExecuteSequence>\n'
  if [[ -f "$PKG/ghalbol_app/resources/icon.ico" ]]; then
    printf '    <Icon Id="AppIcon.ico" SourceFile="%s"/>\n' "$PKG/ghalbol_app/resources/icon.ico"
    printf '    <Property Id="ARPPRODUCTICON" Value="AppIcon.ico"/>\n'
  fi
  printf '    <Directory Id="TARGETDIR" Name="SourceDir">\n'
  printf '      <Directory Id="LocalAppDataFolder">\n'
  printf '        <Directory Id="ProgramsFolder" Name="Programs">\n'
  printf '          <Directory Id="INSTALLFOLDER" Name="%s">\n' "$LABEL_ESC"
} >"$WXS_OPEN"

# exe (with shortcuts) + delete-data helpers + Makepad resource trees
emit_file "$WXS_OPEN" "            " "$PKG/$BIN.exe" 1
emit_file "$WXS_OPEN" "            " "$PKG/delete-local-data.ps1" 2
emit_file "$WXS_OPEN" "            " "$PKG/windows-wipe-prompt.ps1"
DIR_COUNTER=$((DIR_COUNTER + 1))
printf '            <Directory Id="D%s" Name="ghalbol_app">\n' "$DIR_COUNTER" >>"$WXS_OPEN"
emit_tree "              " "$PKG/ghalbol_app"
printf '            </Directory>\n' >>"$WXS_OPEN"
DIR_COUNTER=$((DIR_COUNTER + 1))
printf '            <Directory Id="D%s" Name="makepad_widgets">\n' "$DIR_COUNTER" >>"$WXS_OPEN"
emit_tree "              " "$PKG/makepad_widgets"
printf '            </Directory>\n' >>"$WXS_OPEN"

# Optional Tor / WebTunnel sidecars and any other payload files.
while IFS= read -r -d '' sub; do
  name="$(basename "$sub")"
  skip_top "$name" && continue
  [[ "$name" == "ghalbol_app" || "$name" == "makepad_widgets" ]] && continue
  DIR_COUNTER=$((DIR_COUNTER + 1))
  printf '            <Directory Id="D%s" Name="%s">\n' "$DIR_COUNTER" "$(printf '%s' "$name" | xml_escape)" >>"$WXS_OPEN"
  emit_tree "              " "$sub"
  printf '            </Directory>\n' >>"$WXS_OPEN"
done < <(find "$PKG" -mindepth 1 -maxdepth 1 -type d -print0 | sort -z)
while IFS= read -r -d '' f; do
  name="$(basename "$f")"
  skip_top "$name" && continue
  emit_file "$WXS_OPEN" "            " "$f"
done < <(find "$PKG" -mindepth 1 -maxdepth 1 -type f -print0 | sort -z)

# ghalbol:// + sign-in autostart (same keys as scripts/windows/install.ps1).
COUNTER=$((COUNTER + 1))
PROTO_CID="C$COUNTER"
{
  printf '            <Component Id="%s" Guid="*">\n' "$PROTO_CID"
  printf '              <RegistryValue Root="HKCU" Key="Software\\Classes\\ghalbol" Name="URL Protocol" Type="string" Value="" KeyPath="yes"/>\n'
  printf '              <RegistryValue Root="HKCU" Key="Software\\Classes\\ghalbol" Type="string" Value="URL:%s invite"/>\n' "$LABEL_ESC"
  printf '              <RegistryValue Root="HKCU" Key="Software\\Classes\\ghalbol\\shell\\open\\command" Type="string" Value="&quot;[INSTALLFOLDER]%s.exe&quot; &quot;%%1&quot;"/>\n' \
    "$(printf '%s' "$BIN" | xml_escape)"
  printf '              <RegistryValue Root="HKCU" Key="Software\\Microsoft\\Windows\\CurrentVersion\\Run" Name="%s" Type="string" Value="&quot;[INSTALLFOLDER]%s.exe&quot;"/>\n' \
    "$(printf '%s' "$APP_ID" | xml_escape)" "$(printf '%s' "$BIN" | xml_escape)"
  printf '            </Component>\n'
} >>"$WXS_OPEN"
echo "            <ComponentRef Id=\"$PROTO_CID\"/>" >>"$COMP_REFS_FILE"

{
  printf '          </Directory>\n'
  printf '        </Directory>\n'
  printf '      </Directory>\n'
  printf '      <Directory Id="ProgramMenuFolder">\n'
  printf '        <Directory Id="AppMenuFolder" Name="%s">\n' "$LABEL_ESC"
  printf '          <Component Id="AppMenuFolderComp" Guid="*">\n'
  printf '            <CreateFolder/>\n'
  printf '            <RemoveFolder Id="RemoveAppMenuFolder" On="uninstall"/>\n'
  printf '            <RegistryValue Root="HKCU" Key="SOFTWARE\\Gotigin\\%s" Name="StartMenu" Type="string" Value="1" KeyPath="yes"/>\n' \
    "$LABEL_ESC"
  printf '          </Component>\n'
  printf '        </Directory>\n'
  printf '      </Directory>\n'
  # Predefined DesktopFolder so the app exe component can drop a Desktop .lnk.
  printf '      <Directory Id="DesktopFolder" Name="Desktop"/>\n'
  printf '    </Directory>\n'
  printf '    <Feature Id="Main" Title="%s" Level="1">\n' "$LABEL_ESC"
  printf '      <ComponentRef Id="AppMenuFolderComp"/>\n'
  cat "$COMP_REFS_FILE"
  printf '    </Feature>\n'
  printf '  </Product>\n'
  # Sibling Fragment: wire Finish → PostInstallLaunch when the checkbox is on.
  printf '  <Fragment>\n'
  printf '    <UI>\n'
  printf '      <Publish Dialog="ExitDialog" Control="Finish" Event="DoAction" Value="PostInstallLaunch" Order="1" Condition="WIXUI_EXITDIALOGOPTIONALCHECKBOX = &quot;1&quot; AND NOT Installed"/>\n'
  printf '    </UI>\n'
  printf '  </Fragment>\n'
  printf '</Wix>\n'
} >>"$WXS_OPEN"
mv "$WXS_OPEN" "$WXS"

# --- locate wixl -------------------------------------------------------------
WIXL_BIN="${WIXL:-}"
WIXL_LD=""
if [[ -z "$WIXL_BIN" ]] && command -v wixl >/dev/null 2>&1; then
  WIXL_BIN="$(command -v wixl)"
fi
if [[ -z "$WIXL_BIN" ]]; then
  CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/ghalbol-msitools"
  if [[ ! -x "$CACHE/usr/bin/wixl" ]]; then
    echo "wixl not found - downloading msitools into $CACHE ..."
    mkdir -p "$CACHE"
    base="https://archive.archlinux.org/packages"
    curl -fsSL -o "$CACHE/msitools.pkg.tar.zst" "$base/m/msitools/msitools-0.106-3-x86_64.pkg.tar.zst"
    curl -fsSL -o "$CACHE/gcab.pkg.tar.zst" "$base/g/gcab/gcab-1.6-2-x86_64.pkg.tar.zst"
    tar -I zstd -xf "$CACHE/msitools.pkg.tar.zst" -C "$CACHE"
    tar -I zstd -xf "$CACHE/gcab.pkg.tar.zst" -C "$CACHE"
  fi
  WIXL_BIN="$CACHE/usr/bin/wixl"
  WIXL_LD="$CACHE/usr/lib"
fi

OUT="$ROOT/dist/${OUT_NAME}-${VER}.msi"
echo "Building MSI with $WIXL_BIN ..."
if [[ -n "$WIXL_LD" ]]; then
  export LD_LIBRARY_PATH="$WIXL_LD${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
fi
# Locate the wixl UI extension (system install or downloaded cache).
WIXL_PREFIX="$(cd "$(dirname "$WIXL_BIN")/.." && pwd)"
EXTDIR=""
for cand in "$WIXL_PREFIX/share/wixl-0.106/ext" "/usr/share/wixl-0.106/ext"; do
  if [[ -d "$cand/ui" ]]; then EXTDIR="$cand"; break; fi
done
[[ -n "$EXTDIR" ]] || { echo "wixl UI extension not found (msitools ext/ui)" >&2; exit 1; }
# WixUI_Minimal resolves License.rtf beside the .wxs / via -I: the app's own.
cp -f "$APP_DIR/scripts/License.rtf" "$PKG/License.rtf"
"$WIXL_BIN" --ext ui --extdir "$EXTDIR" --wxidir "$WIXL_PREFIX/share/wixl-0.106/include" -I "$PKG" -o "$OUT" "$WXS"
echo "MSI: $OUT ($(du -h "$OUT" | awk '{print $1}'))"
