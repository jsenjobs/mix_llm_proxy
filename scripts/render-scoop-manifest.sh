#!/usr/bin/env bash
# Render the Scoop manifest from the checked-in template.
# Usage: render-scoop-manifest.sh <owner/repo> <tag> <version> <x64_sha256> <arm64_sha256>
set -euo pipefail

if [ "$#" -ne 5 ]; then
  echo "usage: $0 <owner/repo> <tag> <version> <x64_sha256> <arm64_sha256>" >&2
  exit 2
fi

repository="$1"
tag="$2"
version="$3"
x64_sha256="$4"
arm64_sha256="$5"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
template="${SCOOP_TEMPLATE:-${script_dir}/../packaging/scoop/mix-llm-proxy.json.tmpl}"

if [ ! -f "$template" ]; then
  echo "scoop template not found: $template" >&2
  exit 1
fi

sed \
  -e "s|@@REPOSITORY@@|${repository}|g" \
  -e "s|@@TAG@@|${tag}|g" \
  -e "s|@@VERSION@@|${version}|g" \
  -e "s|@@X64_SHA@@|${x64_sha256}|g" \
  -e "s|@@ARM64_SHA@@|${arm64_sha256}|g" \
  "$template"
