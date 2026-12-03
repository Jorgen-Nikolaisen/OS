#!/usr/bin/env bash
# Run every test of the base OS (host tests of the given code, the kernel
# test suite and the user-space system tests). Same as `make test`.
set -eu
cd "$(dirname "$0")/.."
python3 tools/grade.py --base "$@"
