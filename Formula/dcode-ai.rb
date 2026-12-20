# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.14"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.14/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "1ab06838a1b92aed42158a6f086accf238955f37c276c077efe02df549dcc5cb"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.14/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "982f17fb27d3ac0b97849df9378be373d46298517e42670a7bf15e52f1d7970f"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.14/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0d91aea9cf6efda4bf7fed991cc76e9e3ff25b80100b7f9bcc4c07740d4a5d95"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.14/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "d8607643b7ab3908ff9f8e69818e771750a941d0ce290a633e930acabd24cabb"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
