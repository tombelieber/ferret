class Ferret < Formula
  desc "Time-Machine and AI-agent hardware heat X-Ray CLI for macOS"
  homepage "https://github.com/tombelieber/ferret"
  url "https://github.com/tombelieber/ferret.git", tag: "v1.0.1"
  head "https://github.com/tombelieber/ferret.git", branch: "main"
  license "MIT"

  depends_on :macos
  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args(path: ".")
    generate_completions_from_executable(bin/"ferret", "completion")
  end

  test do
    assert_match "ferret #{version}", shell_output("#{bin}/ferret --version")
    output = shell_output("#{bin}/ferret status --once --no-log --no-color")
    assert_match "Heat Sources", output
  end
end
