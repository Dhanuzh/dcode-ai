# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.0.98"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.98/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "a744e8dba92dcceed024b8cab1ac683c2b8c274ec5db31c1fa363491668fb62a"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.98/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "d57335a2907430d78cbd7c0a0ba586920fd04ed3ecbbf2cb5bfcb6e0d17c694b"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.98/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3a7a20f03bfd42d80621f609c9d0ff9946c8abcb0101a5cc8a817e7a4cd515ff"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.0.98/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "8ac8a981f82a512df47f7019f108bf95c7d3ac79bbce02bfe0b0e4172a70f5c5"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
