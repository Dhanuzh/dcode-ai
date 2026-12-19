# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.12"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.12/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "349b97f7e88b1b76a3291c86d682df9a9181279c2ee1153b6335df32c9ae5b9e"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.12/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "e03940553c62b8d18c789176d248e743f75003bbd9c20bd760c2d0e471a9096b"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.12/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "fb8f32c4bbd8172e626ca7f8bb5bdfcafed721e32919a1e1234513f125848581"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.12/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "a6f2a3f88d8deeadc6aa4a2073ae2307ce69d77d84ccc9779419831bd456edf1"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
