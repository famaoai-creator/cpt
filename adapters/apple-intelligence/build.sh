#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
mkdir -p target
swiftc -warnings-as-errors -parse-as-library -target arm64-apple-macosx26.0 -D CPT_AI_BUNDLE \
  projects/local-ai/swift/*.swift projects/voice/adapters/macos/reason.swift \
  projects/voice/adapters/macos/transcribe.swift adapters/apple-intelligence/*.swift -o target/cpt-apple-ai
