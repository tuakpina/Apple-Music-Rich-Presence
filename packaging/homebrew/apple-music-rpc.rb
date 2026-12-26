class AppleMusicRpc < Formula
  desc "Cross-platform Apple Music Discord Rich Presence daemon"
  homepage "https://github.com/tuakpina/Apple-Music-Rich-Presence"
  version "0.1.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/tuakpina/Apple-Music-Rich-Presence/releases/download/v#{version}/apple-music-rpc-aarch64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_MACOS_ARM64_SHA256"
    end
    on_intel do
      url "https://github.com/tuakpina/Apple-Music-Rich-Presence/releases/download/v#{version}/apple-music-rpc-x86_64-apple-darwin.tar.gz"
      sha256 "REPLACE_WITH_MACOS_X86_64_SHA256"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/tuakpina/Apple-Music-Rich-Presence/releases/download/v#{version}/apple-music-rpc-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_LINUX_ARM64_SHA256"
    end
    on_intel do
      url "https://github.com/tuakpina/Apple-Music-Rich-Presence/releases/download/v#{version}/apple-music-rpc-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "REPLACE_WITH_LINUX_X86_64_SHA256"
    end
  end

  def install
    bin.install "apple-music-rpc"
  end

  service do
    run [opt_bin/"apple-music-rpc", "run"]
    keep_alive true
    log_path var/"log/apple-music-rpc.log"
    error_log_path var/"log/apple-music-rpc.log"
  end

  def caveats
    <<~EOS
      Run the interactive setup wizard (or start right away if a default ID is built in):
        apple-music-rpc setup

      Or start the background service via Homebrew:
        brew services start apple-music-rpc
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/apple-music-rpc --version")
  end
end
