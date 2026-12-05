#!/bin/sh
# Builds build/CrimsonEye.app from main.swift + eye.html (ad-hoc signed, runs locally).
set -eu
cd "$(dirname "$0")"

APP=build/CrimsonEye.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

swiftc -O -swift-version 5 main.swift -o "$APP/Contents/MacOS/CrimsonEye"
cp Info.plist "$APP/Contents/Info.plist"
cp eye.html "$APP/Contents/Resources/eye.html"
codesign --force --sign - "$APP"

echo "built $APP"
