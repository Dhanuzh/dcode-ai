# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.16"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.16/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "c33275f40bb6d985278451b4929cdbfcd2ad33970cfcf2cc66ee705b397ed142"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.16/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "66e7604329c0e1f65cd4e017899f03ad0d3ea562a5bc5fe20229a829ad2509bd"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.16/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "9f15faca5b706ec99a9ad3791daa1bf512e22f46b6f5eb8e1fab5faffdfe3c85"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.16/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "3f022c63974cf1bbee0f9fab8ee7560f3caca105f94b2c6009cc7ad813aee822"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
