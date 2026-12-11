#!/bin/sh
# zed-kot: strip debug symbols and verify no file inside zed-kot.app leaks the
# build machine's $HOME path (SPEC-09 REQ-09.1).
#
# Usage: .zed-kot/strip-build-paths.sh <path to zed-kot.app>
set -e
APP="$1"
if [ ! -d "$APP/Contents" ]; then
	echo "Usage: $0 <path to zed-kot.app>"
	exit 1
fi

HOME_PATH="$(cd "$HOME" && pwd -P)/"

files_with_path() {
	LC_ALL=C /usr/bin/grep -rlF -- "$HOME_PATH" "$APP" || true
}

files_with_path | while IFS= read -r FILE; do
	case "$(file -b "$FILE")" in
		Mach-O*)
			strip -S "$FILE"
			if ! codesign --force --sign - "$FILE" 2>/dev/null; then
				echo "Could not re-sign $FILE after stripping."
				exit 1
			fi
			echo "Stripped debug symbols from ${FILE#"$APP"/}"
			;;
	esac
done

LEFT="$(files_with_path)"
if [ -n "$LEFT" ]; then
	echo "These files inside $APP still reference $HOME_PATH:"
	echo "$LEFT"
	echo "Rebuild with --remap-path-prefix or remove the leaking file before publishing."
	exit 1
fi
echo "Verified: no file inside $APP references $HOME_PATH"
