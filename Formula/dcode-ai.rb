# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.13"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.13/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "324007b6efa6b572a1cb215bc0612813ee26c018c0de2f936a6fc7e909760a77"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.13/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "94b3fabee996dc1a8623e8409da9855d47d4b10f6dec5eb5eb15cb354ac76117"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.13/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "34c8bfcaa513f73b1bd8c7364c1f929ac6a60693f5bfd888f92756acf26a35fc"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.13/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "72c8ff1889b9886034cd82cb1fcadba0ba4f9e3089aa07766310adc3fbe01164"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
