# Homebrew formula for dcode-ai. The release workflow fills in the version
# and checksums, attaches the result (dcode-ai.rb) to each release and commits
# it to Formula/dcode-ai.rb, so this repository is its own tap:
#   brew tap dhanuzh/dcode-ai https://github.com/Dhanuzh/dcode-ai
#   brew install dcode-ai
class DcodeAi < Formula
  desc "Rust terminal coding agent for Claude and GitHub Copilot"
  homepage "https://github.com/Dhanuzh/dcode-ai"
  version "1.3.15"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.15/dcode-ai-aarch64-apple-darwin.tar.gz"
      sha256 "b5d94324f992eb5a827d8ae5f4d3e8d1ae551d43bfea66ddab75d0f11eccde21"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.15/dcode-ai-x86_64-apple-darwin.tar.gz"
      sha256 "1cf9585dd8f774b07f47ab3526381fcaa027a70054ce61dbdd324831d0aed8a3"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.15/dcode-ai-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "d7f57ac148c776f38d5eb5fad8e27bbce434264112143be812657a3ec0fe110e"
    end
    on_intel do
      url "https://github.com/Dhanuzh/dcode-ai/releases/download/v1.3.15/dcode-ai-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "0fa95cff7f44e41836e91e68d2f3e982cf69b8f7eb638df789211ac0d2a08240"
    end
  end

  def install
    bin.install "dcode-ai"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dcode-ai --version")
  end
end
