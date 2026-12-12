# This is a starter template; the live source of truth is the `For maintainers` snippet in each release's notes.
# This formula lives here for discoverability; move to Evil0ctal/homebrew-trolldeploy for actual tap use.
class Trolldeploy < Formula
  desc "Deploy TrollStore helper onto iOS devices from the command line"
  homepage "https://github.com/Evil0ctal/TrollDeploy"
  version "0.1.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Evil0ctal/TrollDeploy/releases/download/v0.1.1/trolldeploy-0.1.1-macos-aarch64.tar.gz"
      # Real hashes: see the 'For maintainers' section of each GitHub Release.
      sha256 "PLACEHOLDER_REPLACED_BY_RELEASE_WORKFLOW"
    end
    on_intel do
      url "https://github.com/Evil0ctal/TrollDeploy/releases/download/v0.1.1/trolldeploy-0.1.1-macos-x86_64.tar.gz"
      # Real hashes: see the 'For maintainers' section of each GitHub Release.
      sha256 "PLACEHOLDER_REPLACED_BY_RELEASE_WORKFLOW"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/Evil0ctal/TrollDeploy/releases/download/v0.1.1/trolldeploy-0.1.1-linux-x86_64.tar.gz"
      # Real hashes: see the 'For maintainers' section of each GitHub Release.
      sha256 "PLACEHOLDER_REPLACED_BY_RELEASE_WORKFLOW"
    end
  end

  def install
    bin.install "trolldeploy"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/trolldeploy --version")
  end
end
