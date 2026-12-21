# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.17"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.17/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "812e4b671a13bcb9366d9f323460ab4d8288e83da1b0a38442f08997af5d0228"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.17/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "1ddfdef8f36dce0ce8640451d33278c5047560993f69f2cf2bf66d85e6fa4413"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.17/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3e9de55f6be0156a13ac914ab6d5417875b3dbcb2ee965c14bf1946e3bd15d60"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.17/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "afc4b546a6e70a0aae8bfa141a37f30a291d14c3314663f3fd897d8079c001a5"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
