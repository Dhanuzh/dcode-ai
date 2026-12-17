# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.11"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.11/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "7181d91608f068c039bb75fb83dc991f32d117753943c1f88fbd2030c0bfb31f"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.11/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "a4b653f6d6424759ff67f6ac5c29a2a25e5bf2713e1895d9ba8b70cea13e5f6c"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.11/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "ce105ca072dbc51ccfa1e80e31ad7ccc605d9c45473f9c94e6d8b8ee85442093"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.11/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "13317619f058adad0f2c424909afd44ed17063aead5fab91018ebead81da33b9"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
