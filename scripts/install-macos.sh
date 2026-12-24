#!/bin/bash
# Builds Horarium.app, signs it with a local certificate, installs it and
# starts it at login. Also installs the `horarium` command line tool to
# ~/.local/bin. Development build for your own Mac: no Developer ID, no
# notarization (Stage 7).
#
#   scripts/install-macos.sh                install, start at login
#   scripts/install-macos.sh --no-login     install, do not start at login
#   scripts/install-macos.sh --uninstall    remove the app, the login item and
#                                           the command line tool
#   scripts/install-macos.sh --uninstall --purge
#                                           also reset the Accessibility and
#                                           Automation grants and delete the
#                                           signing certificate. Never touches
#                                           the recorded data.
#
# Why a certificate: macOS ties the Accessibility and Automation grants to the
# app's code signature. An unsigned or ad hoc build has a new signature on every
# build, so every rebuild would lose the grant. A self-signed certificate that
# the script creates once gives a signature that stays the same across rebuilds
# (the app's identifier plus the certificate), so the grant survives them.
#
# Why a LaunchAgent for "start at login": the app forbids unsafe code, so it
# cannot call SMAppService itself, and the menu has no setting to host a toggle.
# The agent runs the app's own executable, restarts it after a crash and not
# after Quit.
#
# The command line tool: `cargo build --release -p horarium-cli` and a copy to
# ~/.local/bin/horarium (mode 755). The script does not edit shell startup
# files: when ~/.local/bin is not on PATH it prints the line to add. The tool
# only reads the database and the status file and writes the MCP audit file next
# to them, which needs no Accessibility or Automation grant, so it gets an ad hoc signature, not the app's certificate.
# The signature carries the identifier io.github.horarium.cli, which is how
# the script tells its own copy from any other `horarium` in that folder: it
# replaces and removes only its own, and leaves another one alone.
#
# Environment:
#   HORARIUM_SIGN_IDENTITY  SHA-1 of a code-signing identity to use instead of
#                           the script's own certificate
#   HORARIUM_APP_DIR        install here instead of /Applications or
#                           ~/Applications. A later run without this
#                           variable looks only in /Applications and
#                           ~/Applications, so it does not stop or
#                           remove a copy that was installed in a
#                           custom directory.

set -euo pipefail

readonly BUNDLE_ID="io.github.horarium"
readonly APP_NAME="Horarium.app"
readonly CERT_NAME="Horarium Local Development"
readonly AGENT_LABEL="$BUNDLE_ID"
readonly CLI_NAME="horarium"
readonly CLI_IDENTIFIER="$BUNDLE_ID.cli"

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
entitlements="$repo_root/apps/desktop/src-tauri/Entitlements.plist"
agent_plist="$HOME/Library/LaunchAgents/$AGENT_LABEL.plist"
log_dir="$HOME/Library/Logs/Horarium"
domain="gui/$(id -u)"
# The built bundle: set by build_bundle, read by sign_bundle and do_install.
bundle=""
# The built command line tool: set by build_cli, read by install_cli.
cli_binary=""
# Set to yes by uninstall_cli when it removed the tool, not when it left another
# one alone.
cli_removed=no
cli_dir="$HOME/.local/bin"
cli_path="$cli_dir/$CLI_NAME"
# HORARIUM_APP_DIR without trailing slashes, so paths built from it match the
# paths of the running processes.
app_dir_override="${HORARIUM_APP_DIR:-}"
while [ "${#app_dir_override}" -gt 1 ] && [ "${app_dir_override%/}" != "$app_dir_override" ]; do
  app_dir_override="${app_dir_override%/}"
done

die() {
  echo "error: $*" >&2
  exit 1
}

say() {
  echo "==> $*"
}

# `$1` as an extended regular expression that matches only that text, for
# `pgrep -f` and `pkill -f`.
regex_literal() {
  printf '%s' "$1" | sed 's/[][\\.*^$+?(){}|]/\\&/g'
}

usage() {
  sed -n '2,/^$/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

# Where the app is, or should go: $HORARIUM_APP_DIR, else /Applications when
# the user can write there, else ~/Applications.
install_dir() {
  if [ -n "$app_dir_override" ]; then
    echo "$app_dir_override"
  elif [ -w /Applications ]; then
    echo /Applications
  else
    echo "$HOME/Applications"
  fi
}

# Every place a previous install may have left the app.
# Each path once, also when HORARIUM_APP_DIR names one of the defaults.
installed_copies() {
  local dir seen=""
  for dir in "$app_dir_override" /Applications "$HOME/Applications"; do
    case "$seen" in
      *"|$dir|"*) continue ;;
    esac
    seen="$seen|$dir|"
    if [ -n "$dir" ] && [ -d "$dir/$APP_NAME" ]; then
      echo "$dir/$APP_NAME"
    fi
  done
}

require_macos() {
  [ "$(uname -s)" = Darwin ] || die "this script runs on macOS only"
  # uname -m reports the architecture of this shell, so a Rosetta shell
  # (arch -x86_64) on Apple Silicon would look like Intel. hw.optional.arm64
  # is 1 on Apple Silicon regardless of the shell. A missing key is not
  # Apple Silicon.
  local arm64
  arm64="$(sysctl -n hw.optional.arm64 2>/dev/null || true)"
  [ "$arm64" = 1 ] || die "Horarium needs Apple Silicon"
  case "${app_dir_override:-/x}" in
    /) die "HORARIUM_APP_DIR cannot be /" ;;
    /*) ;;
    *) die "HORARIUM_APP_DIR must be an absolute path" ;;
  esac
}

# --- running instance -------------------------------------------------------

# Asks a running Horarium to quit, so it saves its open span (a SIGTERM would
# skip that), and waits for it. Never starts the app.
stop_app() {
  local pattern error
  pattern="$(regex_literal "$1/Contents/MacOS/")"
  if pgrep -f "$pattern" >/dev/null 2>&1; then
    if ! error="$(osascript -e "tell application id \"$BUNDLE_ID\" to quit" 2>&1 >/dev/null)"; then
      say "warning: could not ask Horarium to quit: ${error:-osascript failed}"
    fi
  fi
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    pgrep -f "$pattern" >/dev/null 2>&1 || return 0
    sleep 1
  done
  say "Horarium did not quit in 10 s; stopping it (the open span may be lost)"
  # Unload the agent first: a kill is a failed exit, which would restart it.
  unload_agent
  pkill -f "$pattern" || true
  sleep 1
}

unload_agent() {
  launchctl bootout "$domain/$AGENT_LABEL" >/dev/null 2>&1 || true
}

# --- signing identity -------------------------------------------------------

# SHA-1 hashes of the script's certificate. `security find-identity -v` is not
# used: it hides a self-signed certificate that is not trusted, and this one is
# not meant to be.
cert_hashes() {
  security find-certificate -a -c "$CERT_NAME" -Z 2>/dev/null |
    awk '/^SHA-1 hash:/ { print $3 }' || true
}

create_certificate() {
  say "Creating the local signing certificate \"$CERT_NAME\" (once)"
  local tmp keychain
  tmp="$(umask 077 && mktemp -d)"
  # No `trap`: this runs in a function and the caller's cleanup must not be
  # replaced. The directory is removed on every path below.
  cat >"$tmp/cert.conf" <<EOF
[req]
distinguished_name = dn
prompt = no
x509_extensions = ext
[dn]
CN = $CERT_NAME
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
EOF
  # /usr/bin/openssl is LibreSSL, whose PKCS#12 `security import` accepts. A
  # Homebrew OpenSSL 3 one needs -legacy and is rejected otherwise.
  if ! /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 3650 \
    -config "$tmp/cert.conf" -keyout "$tmp/key.pem" -out "$tmp/cert.pem" 2>/dev/null ||
    ! /usr/bin/openssl pkcs12 -export -inkey "$tmp/key.pem" -in "$tmp/cert.pem" \
      -name "$CERT_NAME" -out "$tmp/id.p12" -passout pass:horarium 2>/dev/null; then
    rm -rf "$tmp"
    die "could not create the certificate with /usr/bin/openssl"
  fi
  keychain="$(security login-keychain | sed 's/^ *"//; s/" *$//')"
  if ! security import "$tmp/id.p12" -k "$keychain" -P horarium -T /usr/bin/codesign >/dev/null; then
    rm -rf "$tmp"
    die "could not import the certificate into $keychain"
  fi
  rm -rf "$tmp"
}

# Prints the SHA-1 of the identity to sign with.
signing_identity() {
  if [ -n "${HORARIUM_SIGN_IDENTITY:-}" ]; then
    echo "$HORARIUM_SIGN_IDENTITY"
    return
  fi
  local hashes count
  hashes="$(cert_hashes)"
  count="$(printf '%s' "$hashes" | grep -c . || true)"
  if [ "$count" -eq 0 ]; then
    create_certificate >&2
    hashes="$(cert_hashes)"
    count="$(printf '%s' "$hashes" | grep -c . || true)"
  fi
  if [ "$count" -ne 1 ]; then
    die "expected one certificate named \"$CERT_NAME\", found $count. Remove the extra ones in Keychain Access, or run: $0 --uninstall --purge"
  fi
  echo "$hashes"
}

# --- build ------------------------------------------------------------------

# Before the first build, so a missing tool is named at once.
require_build_tools() {
  command -v cargo >/dev/null || die "cargo not found; install Rust with rustup (see apps/desktop/README.md)"
  cargo tauri --version >/dev/null 2>&1 || die "the Tauri CLI is missing: cargo install --locked tauri-cli@^2"
  command -v npm >/dev/null || die "npm not found; install Node.js at the version in apps/desktop/ui/.nvmrc"
}

build_bundle() {
  say "Building the window"
  # The app embeds the built window (`frontendDist` in tauri.conf.json).
  (
    cd "$repo_root/apps/desktop/ui"
    npm ci
    npm run build
  )

  say "Building $APP_NAME"
  # Tauri must not sign: the script signs afterwards with its own identity, and
  # a signing identity or certificate in the environment would also make Tauri
  # try to notarize.
  (
    cd "$repo_root/apps/desktop"
    env -u APPLE_SIGNING_IDENTITY -u APPLE_CERTIFICATE -u APPLE_CERTIFICATE_PASSWORD \
      -u APPLE_ID -u APPLE_PASSWORD -u APPLE_TEAM_ID \
      cargo tauri build --bundles app --target aarch64-apple-darwin
  )
  # The target directory moves with CARGO_TARGET_DIR or a Cargo config; ask
  # Cargo where it is, from src-tauri, where the Tauri CLI runs Cargo: a
  # relative CARGO_TARGET_DIR and the config lookup both depend on the
  # directory. plutil reads JSON and ships with macOS.
  local target_dir
  target_dir="$(cd "$repo_root/apps/desktop/src-tauri" &&
    cargo metadata --format-version 1 --no-deps |
    plutil -extract target_directory raw -o - -)" ||
    die "cargo metadata did not name the target directory"
  bundle="$target_dir/aarch64-apple-darwin/release/bundle/macos/$APP_NAME"
  [ -d "$bundle" ] || die "the build did not produce $bundle"
  # The quit request, the login item and the grant reset name the app by
  # this identifier; a bundle with another one would escape all three.
  local built_id
  built_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$bundle/Contents/Info.plist")"
  [ "$built_id" = "$BUNDLE_ID" ] ||
    die "the app's identifier is $built_id, but this script expects $BUNDLE_ID: update BUNDLE_ID"
}

sign_bundle() {
  local identity="$1"
  say "Signing with identity $identity"
  # The first use of a new key may show a keychain dialog: choose "Always Allow".
  if ! codesign --force --sign "$identity" --options runtime --timestamp=none \
    --entitlements "$entitlements" "$bundle"; then
    die "codesign failed. Over SSH the keychain is locked: run this script in a Terminal on the Mac"
  fi
  codesign --verify --strict "$bundle" || die "the signature does not verify"
  local requirement
  requirement="$(codesign -d -r- "$bundle" 2>&1 || true)"
  case "$requirement" in
    *cdhash*) die "the signature is ad hoc (its requirement is a code hash, new on every build); the grant would not survive a rebuild" ;;
  esac
  echo "$requirement" | sed -n 's/^designated => /requirement: /p'
}

# --- command line tool ------------------------------------------------------

build_cli() {
  say "Building the $CLI_NAME command line tool"
  local target_dir
  (
    cd "$repo_root"
    cargo build --release --locked -p horarium-cli --target aarch64-apple-darwin
  )
  # The CLI is in the root workspace, the app in its own: two target folders.
  target_dir="$(cd "$repo_root" &&
    cargo metadata --format-version 1 --no-deps |
    plutil -extract target_directory raw -o - -)" ||
    die "cargo metadata did not name the target directory"
  cli_binary="$target_dir/aarch64-apple-darwin/release/$CLI_NAME"
  [ -f "$cli_binary" ] || die "the build did not produce $cli_binary"
}

# True when `$1` is a regular file (not a link) that this script installed:
# its code signature has our identifier.
is_our_cli() {
  [ -f "$1" ] && [ ! -L "$1" ] || return 1
  # `-dv`: a plain `-d` prints only the path, without the identifier. Into a
  # variable: `grep -q` closing the pipe early would fail the pipeline.
  local details
  details="$(codesign -dv "$1" 2>&1)" || return 1
  printf '%s\n' "$details" | grep -qxF "Identifier=$CLI_IDENTIFIER"
}

install_cli() {
  if [ -e "$cli_path" ] || [ -L "$cli_path" ]; then
    if ! is_our_cli "$cli_path"; then
      say "warning: $cli_path is not the one this script installed; leaving it alone. Remove it and run this script again to install the Horarium one."
      return 0
    fi
  fi
  say "Installing the command line tool to $cli_path"
  mkdir -p "$cli_dir" || die "could not create $cli_dir (Horarium itself is installed and running)"
  # Copy next to it and rename, so a failed copy leaves the installed tool
  # alone and a running instance is not overwritten in place.
  local incoming="$cli_dir/.$CLI_NAME.incoming"
  rm -f "$incoming"
  if ! cp "$cli_binary" "$incoming" ||
    ! chmod 755 "$incoming" ||
    ! codesign --force --sign - --identifier "$CLI_IDENTIFIER" "$incoming"; then
    rm -f "$incoming"
    die "could not install the command line tool to $cli_dir; the installed one is unchanged"
  fi
  if ! mv -f "$incoming" "$cli_path"; then
    rm -f "$incoming"
    die "could not move the command line tool to $cli_path; the installed one is unchanged"
  fi
  echo
  echo "The command line tool is $cli_path (try: $CLI_NAME status)."
  case ":$PATH:" in
    *":$cli_dir:"*) ;;
    *)
      cat <<EOF

$cli_dir is not on your PATH. To use \`$CLI_NAME\` in a terminal, add this line
to ~/.zshrc (or ~/.bash_profile for bash) and open a new terminal:

  export PATH="\$HOME/.local/bin:\$PATH"
EOF
      ;;
  esac
}

uninstall_cli() {
  if [ ! -e "$cli_path" ] && [ ! -L "$cli_path" ]; then
    return 0
  fi
  if is_our_cli "$cli_path"; then
    say "Removing $cli_path"
    rm -f "$cli_path" || die "could not remove $cli_path"
    cli_removed=yes
  else
    say "$cli_path is not the one this script installed; leaving it"
  fi
}

# --- login item -------------------------------------------------------------

write_agent() {
  local executable="$1" xml_executable xml_log
  # The paths go into XML: escape what XML reserves.
  xml_executable="$(printf '%s' "$executable" | sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g')"
  xml_log="$(printf '%s' "$log_dir/horarium.log" | sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g')"
  mkdir -p "$HOME/Library/LaunchAgents" "$log_dir"
  chmod 700 "$log_dir"
  # launchd opens these files itself; create them owner-only first.
  (umask 077 && : >>"$log_dir/horarium.log")
  cat >"$agent_plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$AGENT_LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$xml_executable</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <!-- Restart after a crash, not after Quit (Quit exits with code 0). -->
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
  <key>AssociatedBundleIdentifiers</key>
  <array>
    <string>$BUNDLE_ID</string>
  </array>
  <key>StandardOutPath</key>
  <string>$xml_log</string>
  <key>StandardErrorPath</key>
  <string>$xml_log</string>
</dict>
</plist>
EOF
  chmod 644 "$agent_plist"
}

# --- commands ---------------------------------------------------------------

do_install() {
  local login="$1"
  require_macos
  local identity dest copy executable
  identity="$(signing_identity)"
  require_build_tools
  # Before the app: a failed build here must not leave a signed copy of the app
  # in the target folder.
  build_cli
  build_bundle
  sign_bundle "$identity"

  dest="$(install_dir)"
  mkdir -p "$dest"
  copy="$dest/$APP_NAME"

  say "Installing to $copy"
  # Quit the app before unloading the agent: `launchctl bootout` sends SIGTERM,
  # which would skip the app's save of the open span. A Quit exits with code 0,
  # so the agent does not restart it.
  local old
  local stale=()
  while IFS= read -r old; do
    [ -n "$old" ] || continue
    stop_app "$old"
    [ "$old" = "$copy" ] || stale+=("$old")
  done < <(installed_copies)
  unload_agent
  # An older copy in the other folder would share the bundle identifier.
  for old in ${stale[@]+"${stale[@]}"}; do
    say "Removing the older copy $old"
    rm -rf "$old" || say "warning: could not remove $old (owned by another user? remove it with sudo)"
  done
  # Replace the bundle instead of copying over it: overwriting a signed
  # executable in place can get the next launch killed on Apple Silicon.
  # Copy next to it first, so a failed copy leaves the installed app alone.
  local incoming="$dest/.$APP_NAME.incoming"
  rm -rf "$incoming"
  if ! ditto "$bundle" "$incoming"; then
    rm -rf "$incoming"
    die "could not copy the app to $dest; the installed copy is unchanged"
  fi
  rm -rf "$copy"
  mv "$incoming" "$copy"
  # A second copy with the same identifier confuses Launch Services.
  rm -rf "$bundle"

  executable="$copy/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$copy/Contents/Info.plist")"
  [ -x "$executable" ] || die "no executable at $executable"

  if [ "$login" = yes ]; then
    say "Starting at login (LaunchAgent $agent_plist)"
    write_agent "$executable"
    launchctl enable "$domain/$AGENT_LABEL" >/dev/null 2>&1 || true
    # RunAtLoad starts the app now too: do not also `open` it.
    if ! launchctl bootstrap "$domain" "$agent_plist"; then
      say "warning: the LaunchAgent did not load, so Horarium will not start at login; starting it now. Run this script again to retry."
      open "$copy"
    fi
  else
    rm -f "$agent_plist"
    say "Starting Horarium"
    open "$copy"
  fi

  cat <<EOF

Horarium is installed at $copy and running (clock icon in the menu bar).
Give it Accessibility once: System Settings > Privacy & Security > Accessibility,
add Horarium and switch it on. The grant survives rebuilds made with this script.
See apps/desktop/README.md for the checks and the uninstall steps.
EOF

  # Last, after the app is running and its closing text is printed, so a
  # problem with ~/.local/bin cannot leave the app stopped or hide that text.
  # The build, which can fail for other reasons, ran before anything was
  # stopped.
  install_cli
}

do_uninstall() {
  local purge="$1"
  require_macos
  local copy found=no
  # Quit first, then unload the agent (see do_install).
  while IFS= read -r copy; do
    [ -n "$copy" ] || continue
    found=yes
    say "Removing $copy"
    stop_app "$copy"
    rm -rf "$copy" || die "could not remove $copy (owned by another user? remove it with sudo)"
  done < <(installed_copies)
  unload_agent
  rm -f "$agent_plist"
  [ "$found" = yes ] || say "No installed $APP_NAME found"
  uninstall_cli

  if [ "$purge" = yes ]; then
    say "Resetting the Accessibility and Automation grants"
    local service
    for service in Accessibility AppleEvents; do
      tccutil reset "$service" "$BUNDLE_ID" >/dev/null 2>&1 ||
        say "warning: could not reset the $service grant; run: tccutil reset $service $BUNDLE_ID"
    done
    local hash
    for hash in $(cert_hashes); do
      say "Deleting the signing certificate $hash"
      security delete-identity -Z "$hash" >/dev/null 2>&1 || security delete-certificate -Z "$hash" >/dev/null 2>&1 || true
    done
  fi

  cat <<EOF

Horarium is removed. Your recorded data stays in
~/Library/Application Support/Horarium (delete the folder to erase it).
Logs, if it ran at login: ~/Library/Logs/Horarium.
EOF
  if [ "$cli_removed" = yes ]; then
    echo "The command line tool $cli_path is removed too."
  fi
}

main() {
  local action=install login=yes purge=no arg
  for arg in "$@"; do
    case "$arg" in
      --no-login) login=no ;;
      --uninstall) action=uninstall ;;
      --purge) purge=yes ;;
      -h | --help) usage; exit 0 ;;
      *) usage >&2; die "unknown option: $arg" ;;
    esac
  done
  if [ "$purge" = yes ] && [ "$action" != uninstall ]; then
    die "--purge goes with --uninstall"
  fi
  if [ "$action" = uninstall ]; then
    do_uninstall "$purge"
  else
    do_install "$login"
  fi
}

# Run main only when executed, so scripts/test-install-cli.sh can source the
# functions.
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
