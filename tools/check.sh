#!/bin/sh
# Every test there is, on this computer: BB5_FIRMWARE=firmware.zip tools/check.sh
# Ends with what was skipped. Osmocom's network has its own test, which needs a quiet computer (see README).
cd "$(dirname "$0")/.." || exit 1
log=target/check
mkdir -p "$log"
failed=
part() {
  name=$1
  shift
  began=$(date +%s)
  if "$@" > "$log/$name.txt" 2>&1; then result=passed; else result=FAILED; failed="$failed $name"; fi
  echo "$result  $name, $(($(date +%s) - began)) s"
}

part build cargo build --release -p bb5-cli -p bb5-desktop
part tests cargo test --release --workspace -- --show-output
if node -e "require('playwright')" 2> /dev/null; then
  part web-build web/build.sh
  part browser node web/test.js "$log/browser"
else
  echo "SKIPPED: the browser test needs Node.js with Playwright" | tee "$log/browser.txt"
fi

grep -h "SKIPPED" "$log"/*.txt | sort | uniq -c
if [ -n "$failed" ]; then
  echo "Failed:$failed. See $log."
  grep -h -A 12 "FAILED\|panicked at\|^error" $(for name in $failed; do echo "$log/$name.txt"; done) | head -60
  exit 1
fi
