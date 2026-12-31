# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.24"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.24/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "9dfea6563ddaea0e4a2d7d02a258f60b087b645e6c77e7519dd6b2361279013d"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.24/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "8e4c820047872b221e9a0931f39ddcd800d527f9f1ef39d8f4305e21af5d3daf"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.24/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "c5441064bd833acfe52d53cc24c5b98cbb337d2f2460890a189bb7e495f1088d"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.24/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "8d16965e7dc2f07c44ece8e51a15ecb9e3ac062b111d23a16706ba6e299292bf"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
