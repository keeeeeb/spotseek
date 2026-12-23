# Releasing with your own Mac (self-hosted runner)

GitHub's Mac runners are often unavailable for this repository: a Mac job waits, and GitHub
cancels it ("The job was not acquired by Runner…"). The release can run its one Mac job,
"macOS (Intel and Apple Silicon)", on your own Mac instead. That Mac builds and checks both Mac
apps. On an Apple Silicon Mac, the Apple Silicon app is also smoke-tested again.

Only the Release workflow uses your Mac, and only when you choose it: CI and pull requests stay
on GitHub's runners.

## Once: set up the Mac

1. **Tools.** Install the Xcode command line tools: `xcode-select --install`. That is all:
   the workflow installs Rust and Python itself, and the ffmpeg build needs only the compiler
   and curl. Keep about 10 GB free for the builds.
2. **Register the runner.** On GitHub, open the repository's **Settings → Actions → Runners →
   New self-hosted runner**, choose **macOS** and your Mac's architecture (ARM64 for Apple
   Silicon), and run the **Download** commands it shows in Terminal (they make a folder such as
   `~/actions-runner`).
3. **Configure it with the label `spotseek-release`.** In that folder, run the `config.sh` line
   from the page with `--labels spotseek-release` added:

   ```bash
   ./config.sh --url https://github.com/keeeeeb/spotseek --token <the token on that page> --labels spotseek-release
   ```

   Press Return to keep the defaults for the other questions. Do not install it as a service
   (`svc.sh`): it is safer to start it only when you release.
4. **Protect it from pull requests.** In **Settings → Actions → General → Fork pull request
   workflows**, choose **Require approval for all external contributors**. A runner on a public
   repository runs whatever job reaches it, so a stranger's pull request must never start a
   workflow without your look.

## Each release

1. Start the runner in its folder, and keep the Mac awake while it works:

   ```bash
   cd ~/actions-runner && caffeinate -i ./run.sh
   ```

   It prints `Listening for Jobs`.
2. Start the release with **Mac runner: self-hosted**, on GitHub (Actions → Release → Run
   workflow: branch main, the version, Create a draft release, Mac runner **self-hosted**) or:

   ```bash
   gh workflow run release.yml --repo keeeeeb/spotseek --ref main -f version=X.Y.Z -f draft_release=true -f mac_runner=self-hosted
   ```

3. When the run is done, stop the runner with Ctrl+C.

The first run builds ffmpeg twice and the app twice (about an hour on a laptop); later runs use the
cache.

## To remove it

In the runner folder, `./config.sh remove --token <token>` (the token is on the
**Settings → Actions → Runners** page, under the runner's **Remove** button), then delete the
folder.
