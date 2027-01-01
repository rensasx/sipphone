#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRIPT="$ROOT_DIR/scripts/$(basename "${BASH_SOURCE[0]}")"
cd "$ROOT_DIR"

# The name lives in the engine; the binary has it too (`desktop-ui/tests/architecture.rs`).
APP_NAME="$(sed -n 's/^pub const APP_NAME: &str = "\(.*\)";$/\1/p' crates/sip-core/src/config.rs)"
[[ -n "$APP_NAME" ]] || { echo "no APP_NAME in crates/sip-core/src/config.rs" >&2; exit 1; }
BIN_NAME="$APP_NAME"
SLUG="$(printf '%s' "$APP_NAME" | tr '[:upper:]' '[:lower:]' | tr -d ' ')"
BUNDLE_ID="com.${SLUG}.app"
VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)"
DIST_DIR="$ROOT_DIR/dist"
# The install window of macOS, in points.
DMG_WIDTH=600
DMG_HEIGHT=380
DMG_ICON_Y=190
DOCKER_START_SECS=180

usage() {
  cat >&2 <<USAGE
Usage: $0 [macos|windows|linux|all]
Tools that are missing are installed. Packages go to dist/.
USAGE
  exit 2
}

log() { printf '[build] %s\n' "$*"; }
warn() { printf '[build][warn] %s\n' "$*" >&2; }
die() { warn "$*"; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

MODE="all"
for arg in "$@"; do
  case "$arg" in
    macos | windows | linux | all) MODE="$arg" ;;
    *) usage ;;
  esac
done

case "$(uname -s)" in
  Darwin) HOST="macos" ;;
  Linux) HOST="linux" ;;
  MINGW* | MSYS* | CYGWIN*) HOST="windows" ;;
  *) die "Packages cannot be made on $(uname -s)." ;;
esac

ensure_rust() {
  [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
  if ! has rustup; then
    log "Installing Rust..."
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    . "$HOME/.cargo/env"
  fi
}

ensure_target() {
  local target="$1"
  if ! grep -qx "$target" <<< "$(rustup target list --installed)"; then
    log "Adding Rust target $target..."
    rustup target add "$target"
  fi
}

# Installs packages with Homebrew. Homebrew itself asks for a password, so the user installs it.
brew_install() {
  has brew || die "Homebrew is needed to install $*: see https://brew.sh, then run this again."
  log "Installing $*..."
  brew install "$@"
}

apt_install() {
  has apt-get || die "Install these with the package manager of this system: $*"
  log "Installing $*..."
  sudo apt-get update -qq
  sudo apt-get install -y --no-install-recommends "$@"
}

generate_icns() {
  local out_icns="$1"
  if ! command -v iconutil >/dev/null 2>&1 || ! command -v sips >/dev/null 2>&1 || ! command -v python3 >/dev/null 2>&1; then
    warn "iconutil/sips/python3 not available; skipping .icns generation"
    return 0
  fi

  local workdir
  workdir="$(mktemp -d)"
  local base_png="$workdir/icon_1024.png"
  local iconset="$workdir/${APP_NAME}.iconset"
  mkdir -p "$iconset"

  python3 - "$base_png" <<'PY'
import math, struct, sys, zlib

out_path = sys.argv[1]
S = 512
half = S * 0.5
box_half = S * 0.44
corner = S * 0.22
aa = 1.5

def sd_box(px, py):
    qx = abs(px) - box_half + corner
    qy = abs(py) - box_half + corner
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - corner

def sd_capsule(px, py, ax, ay, bx, by, r):
    pax, pay = px - ax, py - ay
    bax, bay = bx - ax, by - ay
    denom = max(bax*bax + bay*bay, 1e-6)
    h = max(0.0, min(1.0, (pax*bax + pay*bay) / denom))
    return math.hypot(pax - bax*h, pay - bay*h) - r

def sd_arc(px, py, rad, amin, amax, thick):
    ang = math.atan2(py, px)
    if amin <= ang <= amax:
        return abs(math.hypot(px, py) - rad) - thick
    s1, c1 = math.sin(amin), math.cos(amin)
    s2, c2 = math.sin(amax), math.cos(amax)
    d1 = math.hypot(px - rad*c1, py - rad*s1)
    d2 = math.hypot(px - rad*c2, py - rad*s2)
    return min(d1, d2) - thick

def cov(d, w):
    return max(0.0, min(1.0, (-d / w) + 0.5))

rows = bytearray()
for y in range(S):
    rows.append(0)
    py = y + 0.5
    for x in range(S):
        px = x + 0.5
        d_b = sd_box(px - half, py - half)
        bg_a = cov(d_b, aa)
        if bg_a <= 0.0:
            rows.extend((0, 0, 0, 0))
            continue
        t = max(0.0, min(1.0, (px + py) / (2.0 * S)))
        r = 10.0 + (94.0 - 10.0) * t
        g = 132.0 + (92.0 - 132.0) * t
        b = 255.0 + (230.0 - 255.0) * t
        nx = (px - half) / box_half
        ny = (py - half) / box_half
        d_h = min(
            sd_arc(nx + 0.24, ny - 0.24, 0.58, -0.95, 0.02, 0.105),
            sd_capsule(nx, ny, -0.33, -0.39, -0.21, -0.27, 0.115),
            sd_capsule(nx, ny, 0.27, 0.21, 0.39, 0.33, 0.115),
            sd_arc(nx + 0.06, ny - 0.06, 0.34, -1.35, -0.22, 0.055),
            sd_arc(nx + 0.06, ny - 0.06, 0.54, -1.35, -0.22, 0.055),
        )
        ga = cov(d_h, aa / box_half)
        rows.extend((
            int(round(r + (255.0 - r) * ga)),
            int(round(g + (255.0 - g) * ga)),
            int(round(b + (255.0 - b) * ga)),
            int(round(bg_a * 255.0)),
        ))

def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

ihdr = struct.pack(">IIBBBBB", S, S, 8, 6, 0, 0, 0)
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b"")
with open(out_path, "wb") as f:
    f.write(png)
PY

  for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$base_png" --out "$iconset/icon_${sz}x${sz}.png" >/dev/null
    local sz2=$((sz * 2))
    if [ "$sz2" -le 512 ]; then
      sips -z "$sz2" "$sz2" "$base_png" --out "$iconset/icon_${sz}x${sz}@2x.png" >/dev/null
    fi
  done
  iconutil -c icns "$iconset" -o "$out_icns"
  rm -rf "$workdir"
}

# Places the icons and the picture of the mounted install window. Finder keeps this in the
# .DS_Store of the volume, so it has to be asked; without its consent the window stays plain.
arrange_install_window() {
  local volume="$1"
  osascript - "$(basename "$volume")" "$APP_NAME" "$DMG_WIDTH" "$DMG_HEIGHT" "$DMG_ICON_Y" <<'APPLESCRIPT'
on run {volumeName, appName, w, h, iconY}
  set {w, h, iconY} to {w as integer, h as integer, iconY as integer}
  with timeout of 30 seconds
    tell application "Finder" to tell disk volumeName
      open
      set win to container window
      set current view of win to icon view
      set toolbar visible of win to false
      set statusbar visible of win to false
      set opts to icon view options of win
      set arrangement of opts to not arranged
      set icon size of opts to 112
      set text size of opts to 13
      set background picture of opts to file ".background:background.tiff"
      set position of item (appName & ".app") to {w * 27 div 100, iconY}
      set position of item "Applications" to {w * 73 div 100, iconY}
      close
      -- Finder keeps the size only of a window that was resized after it opened again.
      open
      delay 1
      set bounds of container window to {200, 160, 210 + w, 170 + h + 28}
      delay 1
      set bounds of container window to {200, 160, 200 + w, 160 + h + 28}
      update without registering applications
      delay 2
      close
    end tell
  end timeout
end run
APPLESCRIPT
}

# Never by force: Finder writes the look of the window only while the volume is ejected properly.
eject() {
  local attempt
  for attempt in 1 2 3 4 5 6 7 8 9 10; do
    hdiutil detach "$1" >/dev/null 2>&1 && return
    sleep 2
  done
  die "$1 is in use and cannot be ejected."
}

# Packs the app into an install image: the app, a link to Applications and an arrow between them.
create_dmg() {
  local app_dir="$1" dmg_out="$2" workdir="$3"
  local stage="$workdir/stage" draft="$workdir/draft.dmg" art="$workdir/background"
  mkdir -p "$stage/.background"
  cp -R "$app_dir" "$stage/"
  ln -s /Applications "$stage/Applications"

  local scale
  for scale in 1 2; do
    swift "$ROOT_DIR/scripts/macos/dmg-background.swift" \
      "$APP_NAME" "$DMG_WIDTH" "$DMG_HEIGHT" "$DMG_ICON_Y" "$scale" "$art@$scale.png"
  done
  tiffutil -cathidpicheck "$art@1.png" "$art@2.png" -out "$stage/.background/background.tiff" 2>/dev/null

  hdiutil create -volname "$APP_NAME" -srcfolder "$stage" -fs HFS+ -format UDRW -ov "$draft" >/dev/null 2>&1
  local volume
  volume="$(hdiutil attach -readwrite -noverify -noautoopen "$draft" 2>/dev/null | sed -n 's|.*\(/Volumes/.*\)|\1|p')"
  [ -n "$volume" ] || { warn "The install image did not mount."; return 1; }
  arrange_install_window "$volume" || warn "Finder did not arrange the install window; it stays plain."
  eject "$volume"
  hdiutil convert "$draft" -format UDZO -imagekey zlib-level=9 -ov -o "$dmg_out" >/dev/null 2>&1
}

build_macos() {
  [ "$HOST" = "macos" ] || die "macOS packages can be made only on a Mac."
  if ! xcode-select -p >/dev/null 2>&1; then
    xcode-select --install
    die "Finish installing the Apple command line tools in the window that opened, then run this again."
  fi

  # PACKAGE_ARCH makes the package of the other kind of Mac: x86_64 or aarch64.
  local arch="${PACKAGE_ARCH:-$(uname -m)}"
  if [ "$arch" = "arm64" ]; then
    arch="aarch64"
  fi
  local target="${arch}-apple-darwin"
  ensure_target "$target"

  log "Building $APP_NAME v$VERSION for macOS ($target)..."
  cargo build --release --target "$target" -p desktop-ui --bin "$BIN_NAME"

  # Outside dist/: macOS lists every .app it finds, so one left here shows up as a second copy
  # next to the installed one.
  local workdir
  workdir="$(mktemp -d)"
  local app_dir="$workdir/${APP_NAME}.app"
  local contents="$app_dir/Contents"
  mkdir -p "$contents/MacOS" "$contents/Resources"

  cp "target/$target/release/$BIN_NAME" "$contents/MacOS/$BIN_NAME"
  chmod +x "$contents/MacOS/$BIN_NAME"
  generate_icns "$contents/Resources/${APP_NAME}.icns"

  cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>${BIN_NAME}</string>
  <key>CFBundleIconFile</key>
  <string>${APP_NAME}.icns</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>${APP_NAME} requires microphone access for VoIP calls.</string>
</dict>
</plist>
PLIST

  if command -v codesign >/dev/null 2>&1; then
    log "Ad-hoc signing ${APP_NAME}.app..."
    codesign --force --deep --sign - "$app_dir"
  fi

  local dmg_out="$DIST_DIR/${PACKAGE}-macos-${arch}.dmg"
  log "Creating macOS install image: $dmg_out"
  create_dmg "$app_dir" "$dmg_out" "$workdir"
  rm -rf "$workdir"
  log "macOS package ready: $dmg_out"
}

# What building for Windows needs on another system.
ensure_windows_tools() {
  if [ "$HOST" = "macos" ]; then
    local formula
    for formula in llvm lld; do
      brew --prefix --installed "$formula" >/dev/null 2>&1 || brew_install "$formula"
      PATH="$(brew --prefix "$formula")/bin:$PATH"
    done
    export PATH
  else
    has clang && has lld-link || apt_install clang lld llvm
  fi
  if ! has cargo-xwin; then
    log "Installing cargo-xwin..."
    cargo install --locked cargo-xwin
  fi
}

build_windows() {
  local target="x86_64-pc-windows-msvc"
  ensure_target "$target"
  log "Building $APP_NAME v$VERSION for Windows ($target)..."
  # The C runtime goes into the program: a fresh Windows may not have it.
  export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static"
  if [ "$HOST" = "windows" ]; then
    cargo build --release --target "$target" -p desktop-ui --bin "$BIN_NAME"
  else
    ensure_windows_tools
    cargo xwin build --release --target "$target" -p desktop-ui --bin "$BIN_NAME"
  fi

  local out="$DIST_DIR/${PACKAGE}-windows-x64.zip"
  local workdir
  workdir="$(mktemp -d)"
  cp "target/$target/release/${BIN_NAME}.exe" "$workdir/${APP_NAME}.exe"
  rm -f "$out"
  if [ "$HOST" = "windows" ]; then
    powershell -NoProfile -Command \
      "Compress-Archive -Path '$(cygpath -w "$workdir/${APP_NAME}.exe")' -DestinationPath '$(cygpath -w "$out")'"
  else
    has zip || apt_install zip
    (cd "$workdir" && zip -q "$out" "${APP_NAME}.exe")
  fi
  rm -rf "$workdir"
  log "Windows package ready: $out"

  if [ "$HOST" = "windows" ]; then
    build_msi "target/$target/release/${BIN_NAME}.exe"
  else
    warn "The .msi installer is made on Windows only."
  fi
}

# The installer, with WiX 5: from version 6 on WiX asks for a maintenance fee.
build_msi() {
  local wix_version="5.0.2" upgrade_code out="$DIST_DIR/${PACKAGE}-windows-x64.msi"
  upgrade_code="$(sed -n 's/^upgrade-code = "\(.*\)"$/\1/p' crates/desktop-ui/Cargo.toml)"
  [ -n "$upgrade_code" ] || die "no upgrade-code in crates/desktop-ui/Cargo.toml"
  export PATH="$PATH:$HOME/.dotnet/tools"
  if ! has wix; then
    log "Installing WiX $wix_version..."
    dotnet tool install --global wix --version "$wix_version"
  fi
  rm -f "$out"
  wix build -arch x64 -pdbtype none \
    -d "Name=$APP_NAME" -d "Version=$VERSION" -d "UpgradeCode=$upgrade_code" \
    -d "Exe=$(cygpath -w "$1")" \
    -o "$(cygpath -w "$out")" "$(cygpath -w "$ROOT_DIR/scripts/windows/installer.wxs")"
  log "Windows installer ready: $out"
}

# A running Docker: installed when missing, started when it is not running.
ensure_docker() {
  docker info >/dev/null 2>&1 && return
  if [ "$HOST" != "macos" ]; then
    die "Linux packages are made in Docker here: install and start Docker, then run this again."
  fi
  if [ -d /Applications/Docker.app ]; then
    log "Starting Docker..."
    open -g -a Docker
  else
    has colima && has docker || brew_install colima docker
    log "Starting Docker (colima)..."
    colima start --vm-type vz --vz-rosetta
  fi
  local waited=0
  until docker info >/dev/null 2>&1; do
    [ "$waited" -lt "$DOCKER_START_SECS" ] || die "Docker did not start in $DOCKER_START_SECS seconds."
    sleep 3
    waited=$((waited + 3))
  done
}

build_linux() {
  local target="x86_64-unknown-linux-gnu"
  log "Building $APP_NAME v$VERSION for Linux ($target)..."
  if [ "$HOST" = "linux" ]; then
    ensure_target "$target"
    has pkg-config && pkg-config --exists alsa ||
      apt_install build-essential pkg-config libasound2-dev
    cargo build --release --target "$target" -p desktop-ui --bin "$BIN_NAME"
  else
    ensure_docker
    docker run --rm --platform linux/amd64 \
      -v "$ROOT_DIR":/workspace \
      -v "${SLUG}-linux-cargo":/usr/local/cargo/registry \
      -v "${SLUG}-linux-target":/workspace/target-linux \
      -w /workspace \
      rust:1-bookworm \
      bash -c "apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends pkg-config libasound2-dev && CARGO_TARGET_DIR=/workspace/target-linux cargo build --release -p desktop-ui --bin $BIN_NAME && mkdir -p /workspace/target/$target/release && cp /workspace/target-linux/release/$BIN_NAME /workspace/target/$target/release/$BIN_NAME"
  fi

  local out="$DIST_DIR/${PACKAGE}-linux-x64.tar.gz"
  local workdir
  workdir="$(mktemp -d)"
  local folder="$workdir/${PACKAGE}-linux-x64"
  mkdir -p "$folder"
  cp "target/$target/release/$BIN_NAME" "$folder/${BIN_NAME}.bin"
  chmod +x "$folder/${BIN_NAME}.bin"
  cp "$ROOT_DIR/scripts/linux/launch.sh" "$folder/$BIN_NAME"
  chmod +x "$folder/$BIN_NAME"
  cat > "$folder/${APP_NAME}.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=${APP_NAME}
Exec=${BIN_NAME}
Terminal=false
Categories=Network;Telephony;
DESKTOP
  tar -C "$workdir" -czf "$out" "${PACKAGE}-linux-x64"
  rm -rf "$workdir"
  log "Linux package ready: $out"
}

# Several packages: each is made by a run of its own, so that one that fails stops at its first
# error, never packs an old program, and does not stop the others.
build_several() {
  local failed="" system
  for system in macos windows linux; do
    "$BASH" "$SCRIPT" "$system" || failed="$failed $system"
  done
  [ -z "$failed" ] || die "Not made:$failed"
  log "All packages are ready in $DIST_DIR"
}

if [ "$MODE" = "all" ]; then
  build_several
  exit
fi

PACKAGE="$APP_NAME-$VERSION"

mkdir -p "$DIST_DIR"
ensure_rust
"build_$MODE"
