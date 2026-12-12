# This formula lives here for discoverability; move to Evil0ctal/homebrew-trolldeploy for actual tap use.
class Trolldeploy < Formula
  desc "Deploy TrollStore helper onto iOS devices from the command line"
  homepage "https://github.com/Evil0ctal/TrollDeploy"
  version "0.1.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Evil0ctal/TrollDeploy/releases/download/v0.1.0/trolldeploy-v0.1.0-aarch64-apple-darwin.tar.gz"
      # TODO: replaced by the release workflow once it computes the real checksum.
      sha256 "PLACEHOLDER_REPLACED_BY_RELEASE_WORKFLOW"
    end
    on_intel do
      url "https://github.com/Evil0ctal/TrollDeploy/releases/download/v0.1.0/trolldeploy-v0.1.0-x86_64-apple-darwin.tar.gz"
      # TODO: replaced by the release workflow once it computes the real checksum.
      sha256 "PLACEHOLDER_REPLACED_BY_RELEASE_WORKFLOW"
    end
  end

  def install
    bin.install "trolldeploy"
  end

  test do
    system "#{bin}/trolldeploy", "list"
  end
end
