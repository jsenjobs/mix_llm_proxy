#!/usr/bin/env bash
# Publish the Linux .deb packages to the repository's `apt-repo` branch as a
# flat APT repository served over raw.githubusercontent.com.
#
# Usage: publish-apt-repo.sh <github_token> <owner/repo> <deb-search-dir>
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 <github_token> <owner/repo> <deb-search-dir>" >&2
  exit 2
fi

token="$1"
repository="$2"
deb_dir="$3"

if [ ! -d "$deb_dir" ]; then
  echo "deb directory not found: $deb_dir" >&2
  exit 1
fi
# The script changes into the cloned repository below; resolve the caller's
# relative path (CI passes "packages") before that.
deb_dir="$(cd "$deb_dir" && pwd)"

workdir="$(mktemp -d)"
trap 'rm -rf "$workdir"' EXIT

clone_url="https://x-access-token:${token}@github.com/${repository}.git"
GIT_TERMINAL_PROMPT=0 git clone --quiet "$clone_url" "$workdir/repo"
cd "$workdir/repo"
git config user.name "github-actions[bot]"
git config user.email "41898282+github-actions[bot]@users.noreply.github.com"

if git fetch --quiet origin apt-repo 2>/dev/null; then
  git checkout --quiet -B apt-repo FETCH_HEAD
else
  git checkout --quiet --orphan apt-repo
  git rm -rfq --ignore-unmatch .
fi

find "$deb_dir" -type f -name '*.deb' -exec cp {} . \;
if ! compgen -G "*.deb" >/dev/null; then
  echo "no .deb packages found in $deb_dir" >&2
  exit 1
fi

: > Packages
while IFS= read -r deb; do
  base="$(basename "$deb")"
  {
    echo "Package: $(dpkg-deb -f "$deb" Package)"
    echo "Version: $(dpkg-deb -f "$deb" Version)"
    echo "Architecture: $(dpkg-deb -f "$deb" Architecture)"
    echo "Maintainer: $(dpkg-deb -f "$deb" Maintainer)"
    echo "Installed-Size: $(dpkg-deb -f "$deb" Installed-Size)"
    depends="$(dpkg-deb -f "$deb" Depends || true)"
    if [ -n "$depends" ]; then
      echo "Depends: ${depends}"
    fi
    echo "Section: $(dpkg-deb -f "$deb" Section)"
    echo "Priority: $(dpkg-deb -f "$deb" Priority)"
    echo "Homepage: $(dpkg-deb -f "$deb" Homepage)"
    echo "Filename: ./${base}"
    echo "Size: $(stat -c%s "$deb")"
    echo "MD5sum: $(md5sum "$deb" | awk '{print $1}')"
    echo "SHA1: $(sha1sum "$deb" | awk '{print $1}')"
    echo "SHA256: $(sha256sum "$deb" | awk '{print $1}')"
    echo "Description: $(dpkg-deb -f "$deb" Description)"
    echo
  } >> Packages
done < <(find . -maxdepth 1 -type f -name '*.deb' | sort)

gzip -9 -n -c Packages > Packages.gz
{
  echo "Origin: mix-llm-proxy"
  echo "Label: mix-llm-proxy"
  echo "Suite: stable"
  echo "Codename: stable"
  echo "Architectures: amd64 arm64"
  echo "Components: main"
  echo "Description: APT repository for mix-llm-proxy"
  echo "Date: $(LC_ALL=C date -Ru)"
  echo "MD5Sum:"
  for file in Packages Packages.gz; do
    echo " $(md5sum "$file" | awk '{print $1}') $(stat -c%s "$file") ${file}"
  done
  echo "SHA256:"
  for file in Packages Packages.gz; do
    echo " $(sha256sum "$file" | awk '{print $1}') $(stat -c%s "$file") ${file}"
  done
} > Release

git add -A
if git diff --cached --quiet; then
  echo "APT repository is already up to date"
  exit 0
fi
git commit -q -m "apt: update package repository"
git push --quiet origin "HEAD:apt-repo"
echo "Published APT repository to ${repository}#apt-repo"
