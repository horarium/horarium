#!/bin/bash
# Exercises the command line tool functions of scripts/install-macos.sh on any
# system, with a fake `codesign` and a temporary HOME: install, reinstall,
# a foreign `horarium` left alone, uninstall, the PATH hint.
#
#   scripts/test-install-cli.sh
#
# The macOS-only steps (the cargo build, the real signature) are checked on a
# Mac; see the pull request that added this file.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# A fake codesign. `--sign - --identifier X FILE` records X for the content of
# FILE (a signature travels with the file's content, also through a rename);
# `-dv FILE` prints that identifier the way codesign does, on stderr; a plain
# `-d` prints only the path, as the real one does.
mkdir "$work/bin"
cat >"$work/bin/codesign" <<'FAKE'
#!/bin/bash
if [ "$1" = -d ] || [ "$1" = -dv ]; then
  sig="$(dirname "$0")/sig-$(cksum <"$2" | tr -d ' ')"
  [ -f "$sig" ] || { echo "$2: code object is not signed at all" >&2; exit 1; }
  echo "Executable=$2" >&2
  [ "$1" = -dv ] || exit 0
  echo "Identifier=$(cat "$sig")" >&2
  echo "Format=Mach-O thin (arm64)" >&2
  exit 0
fi
[ "$1" = --force ] && [ "$2" = --sign ] && [ "$3" = - ] && [ "$4" = --identifier ] || exit 2
sig="$(dirname "$0")/sig-$(cksum <"$6" | tr -d ' ')"
echo "$5" >"$sig"
FAKE
chmod +x "$work/bin/codesign"

export HOME="$work/home"
mkdir -p "$HOME"
export PATH="$work/bin:$PATH"

# shellcheck source=install-macos.sh
source "$here/install-macos.sh"
set +e

failures=0
check() {
  local what="$1"
  shift
  if "$@"; then
    echo "ok   $what"
  else
    echo "FAIL $what"
    failures=$((failures + 1))
  fi
}
has_text() { grep -qF -- "$2" <<<"$1"; }

cli_binary="$work/built-horarium"
printf 'binary v1' >"$cli_binary"
dest="$HOME/.local/bin/horarium"

out="$(install_cli 2>&1)"
check "install creates the tool" [ -f "$dest" ]
check "install makes it mode 755" [ "$(stat -c %a "$dest" 2>/dev/null || stat -f %Lp "$dest")" = 755 ]
check "install prints the PATH line when the folder is not on PATH" has_text "$out" 'export PATH="$HOME/.local/bin:$PATH"'
check "install leaves no temporary file" [ ! -e "$HOME/.local/bin/.horarium.incoming" ]

out="$(PATH="$HOME/.local/bin:$PATH" install_cli 2>&1)"
check "no PATH line when the folder is on PATH" bash -c '! grep -qF "export PATH" <<<"$1"' _ "$out"

printf 'binary v2' >"$cli_binary"
install_cli >/dev/null 2>&1
check "reinstall replaces its own copy" [ "$(cat "$dest")" = 'binary v2' ]

printf 'other' >"$HOME/.local/bin/other-tool"
uninstall_cli >/dev/null 2>&1
check "uninstall reports the removal" [ "$cli_removed" = yes ]
cli_removed=no
check "uninstall removes the tool" [ ! -e "$dest" ]
check "uninstall keeps the folder" [ -d "$HOME/.local/bin" ]
check "uninstall keeps other files" [ "$(cat "$HOME/.local/bin/other-tool")" = other ]

printf 'foreign' >"$dest"
out="$(install_cli 2>&1)"
check "install leaves a foreign horarium alone" [ "$(cat "$dest")" = foreign ]
check "install says so" has_text "$out" 'leaving it alone'
uninstall_cli >/dev/null 2>&1
check "uninstall leaves a foreign horarium" [ "$(cat "$dest")" = foreign ]
check "uninstall does not report a removal it did not make" [ "$cli_removed" = no ]

# Signed, as a cargo build on Apple Silicon is, but with another identifier.
printf 'foreign signed' >"$dest"
codesign --force --sign - --identifier other.tool "$dest"
install_cli >/dev/null 2>&1
check "install leaves a tool signed by others alone" [ "$(cat "$dest")" = 'foreign signed' ]
uninstall_cli >/dev/null 2>&1
check "uninstall leaves a tool signed by others" [ "$(cat "$dest" 2>/dev/null)" = 'foreign signed' ]

# A link to a file with our signature: only the link itself makes it foreign.
rm -f "$dest"
install_cli >/dev/null 2>&1
mv "$dest" "$work/signed-horarium"
ln -s "$work/signed-horarium" "$dest"
check "the linked file has our signature" is_our_cli "$work/signed-horarium"
install_cli >/dev/null 2>&1
check "install leaves a link" [ -L "$dest" ]
uninstall_cli >/dev/null 2>&1
check "uninstall leaves a link" [ -L "$dest" ]
rm -f "$dest"

uninstall_status=0
uninstall_cli >/dev/null 2>&1 || uninstall_status=$?
check "uninstall with nothing installed succeeds" [ "$uninstall_status" = 0 ]

[ "$failures" = 0 ] || { echo "$failures check(s) failed"; exit 1; }
echo "all checks passed"
