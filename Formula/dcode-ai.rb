# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.2"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.2/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "e377d53971a3b9acd317cc56246baaae8308afd78ddf78509bed18fb554b31d3"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.2/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "4c419490d73843dbbfa833d08e09ead6144abe8258dc32343dbd482bd21d3bb5"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.2/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "03f26bac53cc2ea52707316f9c24aff4a7ecf86e4ffd03eedabb9cdcf5477fe3"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.2/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "f4f9103c2fca048fb8363e08800324932fbcc9a90252ab4cb440ccf75e8c3b22"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
