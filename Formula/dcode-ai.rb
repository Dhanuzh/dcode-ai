# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.2.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.0/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "074829d5c01e35bb9367b53412f2c31af72a4ef44c323d53d47b9c69d23c517a"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.0/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "ed70c1b16e96cb0b974d1f4900c7c8f2c695c495da322187d58402f18ffe330c"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.0/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "7dc02365b68ea0920a2889883b2ca353011a223d717fbcfa8345dc2b881a6a61"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.0/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "092f79fafd82892a5dfcfdd680ce28a89844d53f753b2cb61b2ee0e9faa9d7a2"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
