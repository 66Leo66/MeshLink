#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEPS_DIR="${ROOT_DIR}/.deps"
PATCHES_DIR="${ROOT_DIR}/patches"

EASYTIER_TAG="v2.7.2"
VNT_TAG="v2.0.13"
WINTUN_URL="https://www.wintun.net/builds/wintun-0.14.1.zip"
WINTUN_ZIP_SHA256="07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51"
WINTUN_DLL_SHA256="e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce"

CLEAN=0
WITH_WINTUN=0
for arg in "$@"; do
  case "$arg" in
    --clean) CLEAN=1 ;;
    --wintun) WITH_WINTUN=1 ;;
    *)
      echo "Unknown option: $arg" >&2
      echo "Usage: $0 [--clean] [--wintun]" >&2
      exit 1
      ;;
  esac
done

mkdir -p "${DEPS_DIR}"

clone_and_patch() {
  local name="$1"
  local url="$2"
  local tag="$3"
  local patch_file="$4"
  local dest="${DEPS_DIR}/${name}"

  if [[ "${CLEAN}" -eq 1 && -d "${dest}" ]]; then
    echo "Removing ${dest} for clean setup..."
    rm -rf "${dest}"
  fi

  if [[ ! -d "${dest}/.git" ]]; then
    echo "Cloning ${name} @ ${tag}..."
    git clone --depth 1 --branch "${tag}" "${url}" "${dest}"
  else
    echo "${name} already cloned at ${dest}."
    git -C "${dest}" checkout -- .
    git -C "${dest}" clean -fd
  fi

  if [[ -f "${patch_file}" ]]; then
    echo "Applying patch ${patch_file} to ${name}..."
    git -C "${dest}" apply --check "${patch_file}"
    git -C "${dest}" apply "${patch_file}"
  else
    echo "No patch file found at ${patch_file} (skipping)."
  fi
}

clone_and_patch \
  "EasyTier" \
  "https://github.com/EasyTier/EasyTier.git" \
  "${EASYTIER_TAG}" \
  "${PATCHES_DIR}/easytier-${EASYTIER_TAG}-relay-blacklist.patch"

clone_and_patch \
  "vnt" \
  "https://github.com/vnt-dev/vnt.git" \
  "${VNT_TAG}" \
  "${PATCHES_DIR}/vnt-${VNT_TAG}-relay-blacklist.patch"

if [[ "${WITH_WINTUN}" -eq 1 ]]; then
  WINTUN_DIR="${DEPS_DIR}/wintun/amd64"
  WINTUN_DLL="${WINTUN_DIR}/wintun.dll"
  if [[ -f "${WINTUN_DLL}" ]] && echo "${WINTUN_DLL_SHA256}  ${WINTUN_DLL}" | sha256sum -c --status; then
    echo "wintun.dll already present and verified."
  else
    echo "Downloading official wintun-0.14.1.zip..."
    TMP_ZIP="$(mktemp --suffix=.zip)"
    trap 'rm -f "${TMP_ZIP}"' EXIT
    curl -fsSL "${WINTUN_URL}" -o "${TMP_ZIP}"
    echo "${WINTUN_ZIP_SHA256}  ${TMP_ZIP}" | sha256sum -c -
    mkdir -p "${WINTUN_DIR}"
    python3 -c "
import zipfile
with zipfile.ZipFile('${TMP_ZIP}') as z:
    with open('${WINTUN_DLL}', 'wb') as out:
        out.write(z.read('wintun/bin/amd64/wintun.dll'))
"
    echo "${WINTUN_DLL_SHA256}  ${WINTUN_DLL}" | sha256sum -c -
    echo "Verified ${WINTUN_DLL}."
  fi
fi

echo "Done setting up MeshLink dependencies."
