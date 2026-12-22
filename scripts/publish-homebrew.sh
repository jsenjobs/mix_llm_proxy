#!/usr/bin/env bash
# Publish/update Formula/mix-llm-proxy.rb in the Homebrew tap repository.
#
# Required environment:
#   TAP_TOKEN       fine-grained GitHub token with Contents: read/write on the tap repo
#   REPOSITORY      source repo, e.g. owner/mix_llm_proxy
#   TAG             release tag, e.g. v0.1.0
#   ARM_SHA         sha256 of mix-llm-proxy-aarch64-apple-darwin.tar.gz
#   INTEL_SHA       sha256 of mix-llm-proxy-x86_64-apple-darwin.tar.gz
# Optional:
#   TAP_REPOSITORY  defaults to <owner>/homebrew-tap
#   VERSION         defaults to TAG without a leading "v"
#   TAP_URL         override clone URL (used by tests/self-hosted setups)
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

REPOSITORY="${REPOSITORY:?REPOSITORY is required (owner/repo)}"
TAG="${TAG:?TAG is required (e.g. v0.1.0)}"
VERSION="${VERSION:-${TAG#v}}"
ARM_SHA="${ARM_SHA:?ARM_SHA is required}"
INTEL_SHA="${INTEL_SHA:?INTEL_SHA is required}"
TAP_REPOSITORY="${TAP_REPOSITORY:-${REPOSITORY%%/*}/homebrew-tap}"

if [ -z "${TAP_TOKEN:-}" ]; then
  echo "::error title=Homebrew tap token missing::Create the ${TAP_REPOSITORY} repository and add a fine-grained token with Contents: Read and write as the HOMEBREW_TAP_TOKEN Actions secret." >&2
  exit 1
fi
if ! [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+([-.][0-9A-Za-z.-]+)?$ ]]; then
  echo "unsupported release tag: $TAG" >&2
  exit 1
fi
if ! [[ "$ARM_SHA" =~ ^[0-9a-f]{64}$ ]]; then
  echo "ARM_SHA must be a 64-character lowercase sha256: $ARM_SHA" >&2
  exit 1
fi
if ! [[ "$INTEL_SHA" =~ ^[0-9a-f]{64}$ ]]; then
  echo "INTEL_SHA must be a 64-character lowercase sha256: $INTEL_SHA" >&2
  exit 1
fi

workdir="$(mktemp -d)"
trap 'rm -rf "$workdir"' EXIT

"${script_dir}/render-homebrew-formula.sh" "$REPOSITORY" "$TAG" "$VERSION" "$ARM_SHA" "$INTEL_SHA" \
  > "$workdir/mix-llm-proxy.rb"

tap_url="${TAP_URL:-https://x-access-token:${TAP_TOKEN}@github.com/${TAP_REPOSITORY}.git}"
GIT_TERMINAL_PROMPT=0 git clone --quiet "$tap_url" "$workdir/tap"
cd "$workdir/tap"
git config user.name "github-actions[bot]"
git config user.email "41898282+github-actions[bot]@users.noreply.github.com"

if git ls-remote --exit-code --heads origin >/dev/null 2>&1; then
  branch="$(git symbolic-ref --short HEAD)"
else
  branch="main"
  git checkout -B "$branch"
fi

mkdir -p Formula
cp "$workdir/mix-llm-proxy.rb" Formula/mix-llm-proxy.rb
git add Formula/mix-llm-proxy.rb
if git diff --cached --quiet; then
  echo "Homebrew formula is already up to date for ${TAG}"
  exit 0
fi

git commit -m "mix-llm-proxy ${VERSION}"
git push origin "HEAD:${branch}"
echo "Published mix-llm-proxy ${VERSION} formula to ${TAP_REPOSITORY} (${branch})"
