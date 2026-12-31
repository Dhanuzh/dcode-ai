# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.23"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.23/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "f675147ff2690bba6ae3f7d70c72c45bd91397701a99260075be716fdc5d61a6"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.23/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "f672cef9ab785ace4022d60ce2c31c1cd44c11ff39646e35d29fe64143dc2018"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.23/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "b0092a3795f61bd7ff7a0d260beece3a19a7868db22e9936345d2f159dc280db"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.23/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "e93034042a2a60ca816f93f8d90672c8e2eaba6d5a4556fe8cef4c18db1e00a7"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
