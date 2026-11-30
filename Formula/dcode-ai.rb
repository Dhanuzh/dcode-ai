# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.1.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.1/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "363e667f7964811d5845ef96418a06db1335198281c80d0b997efc9d387a4c92"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.1/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "0637afbe7c4c1f258466672d647a2451232e0d58e4bf17a76f881a4509782ef6"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.1/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "4aa515b740e64931ab2f078c357fa64b90ef6a31af21f2da153808b7242aa58f"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.1/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "143aaed4ebc4f6a0d5c5092d32d36a73654167487e1c1ee7f7919242e7c6ec42"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
