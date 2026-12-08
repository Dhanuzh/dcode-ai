# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.0/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "e34655edd1b796ad1bd7b9f30d5a2849b707938c91e67bddf94c7e9c317bc19c"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.0/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "b7b46038facd46b049eb2ad9ab5cc4cd7ebcadb5bbb540787faee52975abf575"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.0/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "44a88cb90cb5024b2655b31e36b2066e3d05ff7a39acda57ae8bc5d1b241621d"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.0/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "6c4d0886c74e4b23014b3b097d98fada0053ebb6efff4b8e070a0be96f021fc5"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
