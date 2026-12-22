#!/usr/bin/env bash
# Render the Homebrew formula from the checked-in template.
# Usage: render-homebrew-formula.sh <owner/repo> <tag> <version> <arm64_sha256> <x86_64_sha256>
set -euo pipefail

if [ "$#" -ne 5 ]; then
  echo "usage: $0 <owner/repo> <tag> <version> <arm64_sha256> <x86_64_sha256>" >&2
  exit 2
fi

repository="$1"
tag="$2"
version="$3"
arm_sha256="$4"
intel_sha256="$5"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
template="${FORMULA_TEMPLATE:-${script_dir}/../packaging/homebrew/mix-llm-proxy.rb.tmpl}"

if [ ! -f "$template" ]; then
  echo "formula template not found: $template" >&2
  exit 1
fi

sed \
  -e "s|@@REPOSITORY@@|${repository}|g" \
  -e "s|@@TAG@@|${tag}|g" \
  -e "s|@@VERSION@@|${version}|g" \
  -e "s|@@ARM_SHA@@|${arm_sha256}|g" \
  -e "s|@@INTEL_SHA@@|${intel_sha256}|g" \
  "$template"
