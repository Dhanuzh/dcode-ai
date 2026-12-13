# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.8"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.8/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "c029f31f4d3597f9c1dcbed2cb5f63fc43917cef3c504fa63c70fea0a66f2864"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.8/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "8c55afdc7924b87dd52f9682e82a3f63fed6b9e9709812d15651c5257d7b3adf"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.8/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "5f01a0f7d23e8201a1c48a500691bf6866b740cc41738cf5e0cbea0e7c8c5e96"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.8/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "08c69226f7d9b97f6009665b848dfc6564c0cc8a6eadeb0ff78b167960c281e2"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
