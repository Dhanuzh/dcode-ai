# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.1.2"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "e4f0886f0d58edaa1fe8d5ce2b20fb6a105ad1091c8636165295dfc2708d6423"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "3bb1502545d3210e28539b03cb352b83ce9598da6dde3d8054b6dfa113696a0e"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "7e3979ff1a5cafee68ffda6472775ab274182bb76f3df278a1cd5d0dc10a4e28"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.1.2/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "e9be3f1c1d54deb23013a5f7234761981683e2f2efe65cd1345c7b44876c5aef"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
