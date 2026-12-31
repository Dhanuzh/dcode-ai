# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.21"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.21/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "a65a0d4884d993db9e58e883c4f59e548db0317e8bfa61d6d4ccc2a02fcac65b"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.21/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "e0c675a98688aa68962c03f54b33c000aed3010ea49b2cda4dfa6a189af997d0"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.21/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "453381a9dd370fd3e3b1eae5f29d551376d1ad2a0e6b6dcea834929f815a9a34"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.21/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "21e53700b6764d7b4689668ecb5a032898d8b363cd328f0c24955331ebc141ac"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
