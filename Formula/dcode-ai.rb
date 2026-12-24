# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.19"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.19/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "e4a1618acbd6284152ad2490d8b3c89dd22b860af3a67e36e6db8251e8168124"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.19/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "830d0f66f5566cdd8240915df4ec543db196c9559328b89ce091498b47133881"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.19/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "56a911019c9220ea03fa0d4edc9a52ed37d71b050f05099a0ecb42c84ea3d0b3"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.19/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "a093ef961b1828ff42eba699d12b06ed164ebfc2095c495483f168dffaf9f61a"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
