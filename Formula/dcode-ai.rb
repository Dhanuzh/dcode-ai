# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.20"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.20/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "5bdd7d4b83a8ecd08530db1ad14211c7bafc448beaa84ad8c0c2b5fdbd58d27d"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.20/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "b154518e72431f29e7dc8cf57f055de716c790d8b28f8a69238b444d8f9fcc79"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.20/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "6a0e8f555d84594e245f98a5ca3f32db101ede362fb789e5674d0cd365ac24c5"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.20/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "1cc416190ebaebd9f2c915dd2ea26be746a4db6d2edbd50fdee231370621f8af"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
