#!/usr/bin/env bash
set -euo pipefail

# The file that this script really is, also when it was started through a link.
resolve_self() {
  local source_path="$1"
  if command -v readlink >/dev/null 2>&1 && readlink -f "$source_path" >/dev/null 2>&1; then
    readlink -f "$source_path"
    return
  fi
  local dir
  while [[ -L "$source_path" ]]; do
    dir="$(cd -P -- "$(dirname -- "$source_path")" && pwd)"
    source_path="$(readlink "$source_path")"
    [[ "$source_path" != /* ]] && source_path="$dir/$source_path"
  done
  printf '%s/%s\n' "$(cd -P -- "$(dirname -- "$source_path")" && pwd)" "$(basename -- "$source_path")"
}

# The package names this script after the product, and the binary beside it `<name>.bin`.
SELF="$(resolve_self "${BASH_SOURCE[0]}")"
APP="$(basename -- "$SELF")"
BIN="$SELF.bin"

if [[ ! -x "$BIN" ]]; then
  printf '%s: missing or non-executable binary: %s\n' "$APP" "$BIN" >&2
  exit 1
fi

DISTRO_FAMILY="unknown"
DISTRO_NAME="Linux"
INSTALL_CMD=""
IS_IMMUTABLE_STORE=0

REQ_CAPS=""
OPT_CAPS=""
UNKNOWN_LIBS=""
GLIBC_ERRORS=""
LDCONFIG_CACHE=""

lower() {
  printf '%s' "$1" | tr '[:upper:]' '[:lower:]'
}

add_unique() {
  local list="$1" item="$2" existing
  [[ -z "$item" ]] && { printf '%s' "$list"; return; }
  for existing in $list; do
    [[ "$existing" == "$item" ]] && { printf '%s' "$list"; return; }
  done
  if [[ -z "$list" ]]; then
    printf '%s' "$item"
  else
    printf '%s %s' "$list" "$item"
  fi
}

map_distro_token() {
  case "$1" in
    debian | ubuntu | linuxmint | pop | elementary | zorin | kali | raspbian | mx | neon)
      printf 'debian'
      ;;
    fedora | rhel | centos | rocky | almalinux | nobara | bazzite)
      printf 'fedora'
      ;;
    arch | manjaro | endeavour* | garuda | cachyos | steamos)
      printf 'arch'
      ;;
    suse | opensuse* | sles)
      printf 'suse'
      ;;
    void)
      printf 'void'
      ;;
    alpine)
      printf 'alpine'
      ;;
    *)
      printf ''
      ;;
  esac
}

detect_distro() {
  local os_file="${APP_OS_RELEASE:-/etc/os-release}"
  local id="" id_like="" pretty="" line key val token mapped

  if [[ -r "$os_file" ]]; then
    while IFS= read -r line || [[ -n "$line" ]]; do
      line="${line%$'\r'}"
      case "$line" in
        '' | \#*) continue ;;
        *=*) ;;
        *) continue ;;
      esac
      key="${line%%=*}"
      val="${line#*=}"
      val="${val#\"}"
      val="${val%\"}"
      val="${val#\'}"
      val="${val%\'}"
      case "$key" in
        ID) id="$(lower "$val")" ;;
        ID_LIKE) id_like="$(lower "$val")" ;;
        PRETTY_NAME) pretty="$val" ;;
      esac
    done < "$os_file"
  fi

  if [[ -n "$pretty" ]]; then
    DISTRO_NAME="$pretty"
  elif [[ -n "$id" ]]; then
    DISTRO_NAME="$id"
  fi
  [[ "$id" == "nixos" || "$id" == "guix" ]] && IS_IMMUTABLE_STORE=1

  mapped="$(map_distro_token "$id")"
  if [[ -z "$mapped" && -n "$id_like" ]]; then
    for token in $id_like; do
      mapped="$(map_distro_token "$token")"
      [[ -n "$mapped" ]] && break
    done
  fi
  [[ -n "$mapped" ]] && DISTRO_FAMILY="$mapped"

  case "$DISTRO_FAMILY" in
    debian) INSTALL_CMD="sudo apt update && sudo apt install -y" ;;
    fedora) INSTALL_CMD="sudo dnf install -y" ;;
    arch) INSTALL_CMD="sudo pacman -S --needed" ;;
    suse) INSTALL_CMD="sudo zypper install" ;;
    void) INSTALL_CMD="sudo xbps-install -S" ;;
    *) INSTALL_CMD="" ;;
  esac
}

pkg_for() {
  local family="$1" cap="$2"
  case "$family:$cap" in
    debian:alsa) printf 'libasound2' ;;
    fedora:alsa | arch:alsa | void:alsa) printf 'alsa-lib' ;;
    suse:alsa) printf 'libasound2' ;;

    debian:xkbcommon | suse:xkbcommon) printf 'libxkbcommon0' ;;
    fedora:xkbcommon | arch:xkbcommon | void:xkbcommon) printf 'libxkbcommon' ;;

    debian:xkbcommon-x11 | suse:xkbcommon-x11) printf 'libxkbcommon-x11-0' ;;
    fedora:xkbcommon-x11 | arch:xkbcommon-x11 | void:xkbcommon-x11) printf 'libxkbcommon-x11' ;;

    debian:wayland | suse:wayland) printf 'libwayland-client0' ;;
    fedora:wayland) printf 'wayland-libs-client' ;;
    arch:wayland | void:wayland) printf 'wayland' ;;

    debian:x11) printf 'libx11-6 libxcursor1 libxi6 libxrandr2' ;;
    fedora:x11 | void:x11) printf 'libX11 libXcursor libXi libXrandr' ;;
    arch:x11) printf 'libx11 libxcursor libxi libxrandr' ;;
    suse:x11) printf 'libX11-6 libXcursor1 libXi6 libXrandr2' ;;

    debian:portal | fedora:portal | arch:portal | suse:portal | void:portal)
      printf 'xdg-desktop-portal'
      ;;
    debian:keyring | fedora:keyring | arch:keyring | suse:keyring | void:keyring)
      printf 'gnome-keyring'
      ;;
    *) printf '' ;;
  esac
}

packages_for_caps() {
  local caps="$1" result="" cap pkgs pkg
  for cap in $caps; do
    pkgs="$(pkg_for "$DISTRO_FAMILY" "$cap")"
    for pkg in $pkgs; do
      result="$(add_unique "$result" "$pkg")"
    done
  done
  printf '%s' "$result"
}

map_soname_to_cap() {
  case "$1" in
    libasound.so*) printf 'alsa' ;;
    libxkbcommon.so*) printf 'xkbcommon' ;;
    libxkbcommon-x11.so*) printf 'xkbcommon-x11' ;;
    libwayland-client.so*) printf 'wayland' ;;
    libX11.so* | libXcursor.so* | libXi.so* | libXrandr.so*) printf 'x11' ;;
    *) printf '' ;;
  esac
}

has_soname_in_ldconfig() {
  local soname="$1"
  # No pipe into `grep -q`: it stops at the first match, and with `pipefail` the writer that is cut
  # off then turns a found library into a missing one.
  [[ "$LDCONFIG_CACHE" == *"$soname"* ]]
}

check_required() {
  local ldd_out="" line lib cap ldconfig_bin=""

  if command -v ldd >/dev/null 2>&1; then
    ldd_out="$(ldd "$BIN" 2>&1 || true)"
    while IFS= read -r line; do
      if [[ "$line" == *"not found"* && "$line" == *"GLIBC_"* ]]; then
        local glibc_ver="${line#*GLIBC_}"
        glibc_ver="GLIBC_${glibc_ver%%[!0-9.]*}"
        GLIBC_ERRORS="$(add_unique "$GLIBC_ERRORS" "$glibc_ver")"
      elif [[ "$line" == *"=> not found"* ]]; then
        lib="${line%% => not found*}"
        lib="${lib#"${lib%%[![:space:]]*}"}"
        lib="${lib%"${lib##*[![:space:]]}"}"
        cap="$(map_soname_to_cap "$lib")"
        if [[ -n "$cap" ]]; then
          REQ_CAPS="$(add_unique "$REQ_CAPS" "$cap")"
        else
          UNKNOWN_LIBS="$(add_unique "$UNKNOWN_LIBS" "$lib")"
        fi
      fi
    done <<< "$ldd_out"
  fi

  if [[ "$IS_IMMUTABLE_STORE" -eq 0 ]]; then
    if command -v ldconfig >/dev/null 2>&1; then
      ldconfig_bin="ldconfig"
    elif [[ -x /sbin/ldconfig ]]; then
      ldconfig_bin="/sbin/ldconfig"
    fi
  fi

  if [[ -n "$ldconfig_bin" ]] && LDCONFIG_CACHE="$("$ldconfig_bin" -p 2>/dev/null)"; then
    has_soname_in_ldconfig "libxkbcommon.so.0" || REQ_CAPS="$(add_unique "$REQ_CAPS" "xkbcommon")"
    if [[ -n "${WAYLAND_DISPLAY:-}" ]]; then
      has_soname_in_ldconfig "libwayland-client.so.0" || REQ_CAPS="$(add_unique "$REQ_CAPS" "wayland")"
    elif [[ -n "${DISPLAY:-}" ]]; then
      has_soname_in_ldconfig "libX11.so.6" || REQ_CAPS="$(add_unique "$REQ_CAPS" "x11")"
      has_soname_in_ldconfig "libxkbcommon-x11.so.0" || REQ_CAPS="$(add_unique "$REQ_CAPS" "xkbcommon-x11")"
    fi
  fi
}

dbus_names() {
  if command -v busctl >/dev/null 2>&1; then
    busctl --user list --no-legend 2>/dev/null || true
  elif command -v gdbus >/dev/null 2>&1; then
    gdbus call --session --dest org.freedesktop.DBus \
      --object-path /org/freedesktop/DBus \
      --method org.freedesktop.DBus.ListNames 2>/dev/null || true
  elif command -v dbus-send >/dev/null 2>&1; then
    dbus-send --session --dest=org.freedesktop.DBus --type=method_call --print-reply \
      /org/freedesktop/DBus org.freedesktop.DBus.ListNames 2>/dev/null || true
  fi
}

check_optional() {
  local names=""
  [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]] && return 0
  names="$(dbus_names)"
  [[ -z "$names" ]] && return 0
  [[ "$names" == *org.freedesktop.portal.Desktop* ]] || \
    OPT_CAPS="$(add_unique "$OPT_CAPS" "portal")"
  [[ "$names" == *org.freedesktop.secrets* ]] || \
    OPT_CAPS="$(add_unique "$OPT_CAPS" "keyring")"
}

show_error() {
  local msg="$1"
  printf '%s\n' "$msg" >&2
  if [[ ! -t 2 && ( -n "${WAYLAND_DISPLAY:-}" || -n "${DISPLAY:-}" ) ]]; then
    if command -v zenity >/dev/null 2>&1; then
      zenity --error --title="$APP" --text="$msg" >/dev/null 2>&1 || true
    elif command -v kdialog >/dev/null 2>&1; then
      kdialog --title "$APP" --error "$msg" >/dev/null 2>&1 || true
    elif command -v notify-send >/dev/null 2>&1; then
      notify-send -u critical "$APP" "$msg" >/dev/null 2>&1 || true
    elif command -v xmessage >/dev/null 2>&1; then
      xmessage -center "$msg" >/dev/null 2>&1 || true
    fi
  fi
}

has_required_failures() {
  [[ -n "$REQ_CAPS" || -n "$UNKNOWN_LIBS" || -n "$GLIBC_ERRORS" ]]
}

format_required_error() {
  local pkgs
  pkgs="$(packages_for_caps "$REQ_CAPS")"
  printf '%s cannot start on %s.\n' "$APP" "$DISTRO_NAME"
  if [[ -n "$GLIBC_ERRORS" ]]; then
    printf '\nSystem glibc is older than this binary requires (%s).\n' "$GLIBC_ERRORS"
    printf 'Build from source on this system: cargo build --release -p desktop-ui --bin %s\n' "$APP"
  fi
  if [[ "$DISTRO_FAMILY" == "alpine" ]]; then
    printf '\nAlpine Linux uses musl libc; this binary requires glibc (install gcompat or build from source).\n'
  fi
  if [[ -n "$REQ_CAPS" || -n "$UNKNOWN_LIBS" ]]; then
    printf '\nMissing required libraries/capabilities:\n'
    [[ -n "$REQ_CAPS" ]] && printf '  - %s\n' $REQ_CAPS
    [[ -n "$UNKNOWN_LIBS" ]] && printf '  - %s\n' $UNKNOWN_LIBS
  fi
  if [[ -n "$INSTALL_CMD" && -n "$pkgs" ]]; then
    printf '\nInstall required packages:\n  %s %s\n' "$INSTALL_CMD" "$pkgs"
  elif [[ -n "$UNKNOWN_LIBS" && -z "$pkgs" ]]; then
    printf '\nInstall the packages providing the libraries above using your distribution package manager.\n'
  fi
}

print_check_report() {
  local req_pkgs opt_pkgs
  req_pkgs="$(packages_for_caps "$REQ_CAPS")"
  opt_pkgs="$(packages_for_caps "$OPT_CAPS")"

  printf 'Distro: %s (family: %s)\n' "$DISTRO_NAME" "$DISTRO_FAMILY"
  if has_required_failures; then
    printf 'Required: MISSING\n'
    format_required_error
  else
    printf 'Required: OK\n'
  fi

  if [[ -n "$OPT_CAPS" ]]; then
    printf 'Optional desktop services missing: %s\n' "$OPT_CAPS"
    if [[ -n "$INSTALL_CMD" && -n "$opt_pkgs" ]]; then
      printf 'Install optional packages (KDE uses KWallet instead of gnome-keyring):\n  %s %s\n' \
        "$INSTALL_CMD" "$opt_pkgs"
    fi
  else
    printf 'Optional desktop services: OK\n'
  fi
}

detect_distro
check_required
check_optional

if [[ "${1:-}" == "--check" ]]; then
  print_check_report
  if has_required_failures; then
    exit 1
  fi
  exit 0
fi

if has_required_failures; then
  show_error "$(format_required_error)"
  exit 1
fi

if [[ -n "$OPT_CAPS" && -t 2 ]]; then
  printf "%s: optional desktop services missing (%s); run '%s --check' for details.\n" "$APP" \
    "$OPT_CAPS" "$0" >&2
fi

exec "$BIN" "$@"
