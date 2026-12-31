# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.22"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.22/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "5f8dc6b7f025eda7424e9099b8bf1ac76b7c570e194937558f974762db98d852"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.22/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "2db6f8aefec94858dfa8fc63971989796608a276ec298524fd08c4f9f4bd72da"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.22/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "3226e68bdf93b6d7da76b381ff2e87515d3b4d508740a5a038be81cffcebd353"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.22/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "ec5a00772ca2156d7b699d6de9348648b06f5d304ec2fe1ed491e21d45c9efd3"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
