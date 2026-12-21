#!/bin/sh
# Cargo runner: signs the binary with $QUARRY_SIGN_IDENTITY, then runs it.
# The keychain ties "Always Allow" to the signature (identifier + certificate), not to the file, so
# the identifier must not change between builds: cargo's hash suffix on test binaries is dropped.
bin="$1"
shift
if [ -n "$QUARRY_SIGN_IDENTITY" ]; then
  id="io.github.kamilyrb.$(basename "$bin" | sed -E 's/-[0-9a-f]{16}$//')"
  codesign --force --sign "$QUARRY_SIGN_IDENTITY" --identifier "$id" "$bin" 2>/dev/null ||
    echo "quarry: could not sign $bin with '$QUARRY_SIGN_IDENTITY'; running it unsigned" >&2
fi
exec "$bin" "$@"
