# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.3"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.3/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "1a3432f3ecfdc99d4f6ff9168987be8806230e2d3042e584141c9918b85101e0"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.3/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "31fdec2b96746bc1a9bc8f4b6cddaab0ae0b4bbd2a983e5c1c9beaa39d6f218d"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.3/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "e49459b26be43934c2f166a0dc89dade0572bc56e18ff8f57ecaf05509beff60"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.3/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "7cf1044250fd2be32850f671a0cce3c1d6bb40da1aade25d015fba5c1ff86097"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
