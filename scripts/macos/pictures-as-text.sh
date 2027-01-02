#!/usr/bin/env bash
# Prints the pictures in <folder> into the log, one line each: "picture <name> <base64 of a JPEG>".
set -euo pipefail
for picture in "$1"/*.png; do
  sips -Z 1000 -s format jpeg -s formatOptions 60 "$picture" --out "$1/small.jpg" >/dev/null
  echo "picture $(basename "$picture") $(base64 -i "$1/small.jpg")"
done
rm -f "$1/small.jpg"
