# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.2.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.1/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "325c43bb73eaf9ff825366fc216b26e2b62fad6d128572ffcaa24a604cc28d37"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.1/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "e730aa694ac2bf5ab5e688d030aa5019b6c78a28e47b3b8597e2e86efe17db52"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.1/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "4f47977c7330026e414e26b4c3fd114dc3746c461f6184082253bf6160a7f11a"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.2.1/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "cb5f8fea5ce083e2d2497dbb2172b09d2eb6b8023523e0aacb9457cb67a664e1"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
