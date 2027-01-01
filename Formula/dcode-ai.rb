# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.26"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.26/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "cfe7d01720c6d548dc4607364360bdba503b5b1603362afd336dbc936a221a56"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.26/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "9b8c7e01feb6e349c1d049ac99a99b16f53a0747b72125b9d0914fa052dc5adf"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.26/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3c51d3146e3e63ea457f26a7f4cc6946d2231815d66299a7f1836a58051debf9"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.26/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "0be4c66c779c9a9d52e7ee7384e4fc8b1815e227b931ce4783a3ad1a5680888b"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
