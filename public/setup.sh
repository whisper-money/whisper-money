#!/usr/bin/env bash
# The installer of Whisper Money 0.x, which ran the PHP app. Since 1.0.1 there is no PHP app: run the
# Docker image instead.
cat >&2 <<'MESSAGE'
This installer is retired: Whisper Money runs from its Docker image now.

  New install:  https://github.com/whisper-money/whisper-money#running-with-docker-production-image
  Existing setup.sh install: don't run `whispermoney upgrade`. Pin it to the last 0.x release with
                `git checkout v0.2.16` in its directory (README.md, "Upgrading from 0.x").
MESSAGE
exit 1
