# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.0.99"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.99/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "65804e4b5beec55b273a329fa42cae12f2a8bca0a38f62db0a4a882ebc8693a3"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.99/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "887f48138a61e4bf47b81aecaefade1dfbef79c0f3c9ca18d121ebbdf9019ffe"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.99/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "794399a8d5c0a56193b4c357d666fa5c45bda1f6b5b240ababac73b895595d9a"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.99/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "f1d528142d3916daa3e15c9eb72f591056d7363927efea49d66c290bd4487f4b"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
