#!/usr/bin/env bash
# Builds tests/web/www/conformance.js from conformance.ts, for the browser:
#   tests/web/build.sh && node tests/web/server.mjs 8765   # then open http://127.0.0.1:8765/
# ESBUILD: an esbuild binary (default: the one in ream-dev's node_modules).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ESBUILD="${ESBUILD:-$HERE/../../../../node_modules/.pnpm/esbuild@0.28.2/node_modules/esbuild/bin/esbuild}"
# esbuild misreads absolute paths holding "--=": relative paths.
cd "$HERE"
"$ESBUILD" conformance.ts --bundle --format=esm --target=es2020 --log-level=warning --outfile=www/conformance.js
