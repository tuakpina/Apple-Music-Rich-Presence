class AppleMusicRpc < Formula
  desc "Cross-platform Apple Music Discord Rich Presence daemon"
  homepage "https://github.com/tuakpina/Apple-Music-Rich-Presence"
  url "https://github.com/tuakpina/Apple-Music-Rich-Presence.git", branch: "main"
  version "0.1.0"
  license "MIT"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
  end

  service do
    run [opt_bin/"apple-music-rpc", "run"]
    keep_alive true
    log_path var/"log/apple-music-rpc.log"
    error_log_path var/"log/apple-music-rpc.log"
  end

  def caveats
    <<~EOS
      Run the interactive setup wizard:
        apple-music-rpc setup

      Or start the background service via Homebrew:
        brew services start apple-music-rpc
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/apple-music-rpc --version")
  end
end
