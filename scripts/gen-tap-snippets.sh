#!/usr/bin/env bash
# Print a "For maintainers" markdown block with a Homebrew formula and a Scoop
# manifest for a release. Usage: gen-tap-snippets.sh <tag> [asset-dir]
# SHA256 values come from the .sha256 sidecars written by release.yml.
set -euo pipefail

TAG="${1:?usage: gen-tap-snippets.sh <tag> [asset-dir]}"
DIR="${2:-dist}"
VER="${TAG#v}"
REPO="Evil0ctal/TrollDeploy"
BASE="https://github.com/${REPO}/releases/download/${TAG}"
F='```'

sha() {
  local f="$DIR/$1"
  if [[ -f "$f.sha256" ]]; then
    awk '{print $1}' "$f.sha256"
  elif [[ -f "$f" ]]; then
    (sha256sum "$f" 2>/dev/null || shasum -a 256 "$f") | awk '{print $1}'
  else
    echo "error: neither $f.sha256 nor $f found" >&2
    exit 1
  fi
}

MAC_ARM="trolldeploy-${VER}-macos-aarch64.tar.gz"
MAC_X64="trolldeploy-${VER}-macos-x86_64.tar.gz"
LINUX="trolldeploy-${VER}-linux-x86_64.tar.gz"
WIN="trolldeploy-${VER}-windows-x86_64.zip"
S_MAC_ARM=$(sha "$MAC_ARM")
S_MAC_X64=$(sha "$MAC_X64")
S_LINUX=$(sha "$LINUX")
S_WIN=$(sha "$WIN")

cat <<EOF

---

<details><summary>For maintainers · 维护者补录 (Homebrew tap / Scoop bucket snippets)</summary>

### Homebrew tap (Evil0ctal/homebrew-trolldeploy)

Paste into \`Formula/trolldeploy.rb\` / 粘贴到 \`Formula/trolldeploy.rb\`:

${F}ruby
class Trolldeploy < Formula
  desc "Deploy TrollStore helper onto iOS devices from the command line"
  homepage "https://github.com/${REPO}"
  version "${VER}"
  license "MIT"

  on_macos do
    on_arm do
      url "${BASE}/${MAC_ARM}"
      sha256 "${S_MAC_ARM}"
    end
    on_intel do
      url "${BASE}/${MAC_X64}"
      sha256 "${S_MAC_X64}"
    end
  end

  on_linux do
    on_intel do
      url "${BASE}/${LINUX}"
      sha256 "${S_LINUX}"
    end
  end

  def install
    bin.install "trolldeploy"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/trolldeploy --version")
  end
end
${F}

### Scoop bucket

Paste into \`bucket/trolldeploy.json\` / 粘贴到 \`bucket/trolldeploy.json\`:

${F}json
{
    "version": "${VER}",
    "description": "Batch-deploy IPA files to iOS devices through the TrollStore helper",
    "homepage": "https://github.com/${REPO}",
    "license": "MIT",
    "architecture": {
        "64bit": {
            "url": "${BASE}/${WIN}",
            "hash": "${S_WIN}"
        }
    },
    "extract_dir": "trolldeploy-${VER}-windows-x86_64",
    "bin": "trolldeploy.exe",
    "checkver": { "github": "https://github.com/${REPO}" },
    "autoupdate": {
        "architecture": {
            "64bit": {
                "url": "https://github.com/${REPO}/releases/download/v\$version/trolldeploy-\$version-windows-x86_64.zip",
                "hash": { "url": "\$url.sha256" }
            }
        },
        "extract_dir": "trolldeploy-\$version-windows-x86_64"
    }
}
${F}

</details>
EOF
