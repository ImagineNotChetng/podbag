# Contributing to podbag

Thank you for helping. Bug reports, fixes and new features are all welcome.

**We strongly encourage you to use AI tools for open source contributions to Podbag.**
Use them to explore the code, write a first draft, or think of test cases.
Review the result and run the checks that apply to your change.

Looking for a place to start? Browse the [open issues for first-time contributors](https://github.com/SteelCrab/podbag/issues?q=is%3Aissue%20is%3Aopen%20no%3Aassignee%20label%3A%22good%20first%20issue%22%20label%3A%22help%20wanted%22).

## Contents

- [Issue format](#issue-format)
- [Report a problem](#report-a-problem)
- [Build](#build)
- [Test](#test)
- [Pull requests](#pull-requests)
- [Release](#release)
- [Translations](#translations)
- [Website](#website)
- [License](#license)

## Issue format

Write every issue in English. Use these headings in order, with one short bullet under each.

- `## Summary` describes the problem or requested change.
- `## Architecture` names the components involved and how they interact.
- `## Implementation` describes the proposed change or the steps to reproduce a bug.
- `## Note` records a constraint, test result, or other relevant detail.

Every issue must include a fenced `mermaid` diagram directly after the Architecture bullet.
For example, an Android build issue can show how the CLI reaches the CI artifact.

```mermaid
flowchart LR
    build["Cargo build for Android ARM64"] --> linker["Android NDK linker"]
    linker --> cli["podbag CLI"]
    cli --> artifact["CI artifact"]
```

## Report a problem

If you attach screenshots, show the current bug in English. Describe the expected
behavior in words. Leave the before-and-after comparison for the pull request.

Open an issue. Include:

- the command you ran,
- what you expected, and what happened,
- the output of `podbag --version` and `podbag check`.

## Build

```sh
cargo build    # the program and the library
```

- Build instructions for Linux, Android, macOS and Windows: [docs/build.md](docs/build.md).

## Test

### On any system

```sh
cargo test     # unit tests; tests that need Linux are skipped elsewhere
```

### Offline installer tests

If you change `install.sh`, run the installer tests from the repository root
on Linux or macOS:

```sh
sh tests/install.sh
```

The suite uses local release fixtures and a temporary installation directory.
It needs neither network access nor sudo.

### Linux tests from a Mac

podbag uses Linux kernel features, so most tests run on Linux. On a Mac,
[lima](https://lima-vm.io) runs them in a VM:

```sh
dev/vm.sh up           # create and set up the podbag-dev VM (once)
dev/vm.sh test         # cargo test in the VM, without root
dev/vm.sh test-root    # cargo test in the VM, as root
dev/vm.sh static       # the static release binary, and a check of its size
```

### More tests

- `PODBAG_TEST_NETWORK=1` adds the tests that pull images or use the network.
- `PODBAG_TEST_MACOS_VM=1 cargo test --test macos_vm` tests the macOS VM
  on an Apple Silicon Mac with the [arm64 guest](docs/build.md#macos). Hosted CI builds
  the guest and packages but does not boot the VM in the release workflow.
- The `Windows Training coverage` workflow does every Training course on Windows through
  the CLI, the TUI and Podbag Desktop (`dev/qa/windows_training.py`). Start it from the
  Actions page for a CI run of main or for a release. A failure whose cause is known is a
  line of `dev/qa/windows-training-known.json`.

### Podbag Desktop

The app is three crates: `ui/` (its UI layer), `desktop-core/` (the engine and system
calls, with sample data under the `mock` feature) and `desktop/`. Their tests drive the
window on sample data, without a window or a GPU:

```sh
cargo test -p podbag-ui -p podbag-desktop-core -p podbag-desktop --all-features
cargo run -p podbag-desktop -- --mock   # the app on sample data
```

On Linux, `--all-features` builds the tray item: install `libgtk-3-dev` first.

The packages, one script each ([docs/build.md](docs/build.md) has the details):

- macOS (Apple Silicon): `desktop/bundle-macos.sh release` makes `podbag.app`;
  `dev/macos/release-files.sh` makes the release ZIP with the CLI and its VM guest.
- Windows: `desktop/windows/build-msi.ps1` makes the MSI with WiX, and
  `desktop/windows/test-installed.ps1` installs, opens and removes it (CI runs it on a
  fresh install and on an upgrade from 0.3.2).
- Linux: `desktop/linux/package.sh` makes the `.deb` and the `.rpm` with nFPM.
  [Build the Arch package](docs/build.md#build-the-arch-package) from the same RPM with `makepkg`.
  `desktop/linux/test-installed.sh` opens the installed app under Xvfb.

### End-to-end tests

They pull real images from `mirror.gcr.io`, and compare podbag with Docker (or Podman,
when no Docker daemon runs):

```sh
tests/e2e/run.sh                     # .pyc files, cron, a damaged file in the store
tests/e2e/nginx.sh                   # nginx with podbag, and with the docker CLI on its API
PODBAG_E2E_ROOT=1 tests/e2e/run.sh   # as root
PODBAG=./target/debug/podbag tests/e2e/nginx.sh   # another podbag binary
```

In the VM: `dev/vm.sh run bash -c 'cargo build && PODBAG=$CARGO_TARGET_DIR/debug/podbag tests/e2e/run.sh'`.

## Pull requests

- Link a Podbag issue with `Closes #123` in the PR body.
- Use the branch format `type/issue-number-description`, such as `fix/123-startup-time`.
- Write short English bullets under `## Summary` and `## Verification`.
- Follow the [verification screenshot requirements](#verification-screenshots).
- The **PR contribution bot** updates one comment on ready pull requests targeting `main`. It lists any items to fix without failing CI. Maintainers can rerun just the bot from Actions with the PR number.
- One change per pull request, with tests for new behavior.
- Handle every error explicitly, including in tests. Use `?` to propagate errors or
  `match` to handle them locally. Never silently discard an error.
- Use `unwrap()` only when a panic is intentional and the reason is clear from the
  code or test. Otherwise, handle the failure or propagate it to the caller.
- Run `cargo fmt`.
- Leave no compiler warnings.
- `cargo test` must pass. CI checks Linux, macOS and Windows. On Linux it also runs the
  store's integration tests, the end-to-end tests and nginx, without root and as root.
- Commit messages are one line: `type: what changed`. Types: `feat`, `fix`, `docs`,
  `test`, `refactor`, `chore`.

### Verification screenshots

Embed screenshots under `## Verification` in the PR body. Use English for all visible
text, including menus, error messages, terminal output, and test results. Write captions
and alt text in English. Check that each image renders on GitHub.

For a **bug fix**, include a **Before** and **After** screenshot for each affected
interface. Repeat the same steps with the same input, data, and environment. Label
each pair and point out the value or behavior that changed.

| Interface | Before | After |
| --- | --- | --- |
| CLI | Command and incorrect output | Same command and corrected output |
| GUI (Podbag Desktop) | Screen showing the bug | Same screen showing the fix |
| TUI (terminal interface) | Terminal view showing the bug | Same view after the same key sequence |

If the bug affects all three interfaces, include six screenshots. For a bug with no
visible interface, show the same command or regression test failing and then passing.

For **other changes**, include at least one screenshot of the changed screen,
command output, or test results.

## Release

- Open a pull request that sets the new version and adds its changelog section:
  - the version in `Cargo.toml`, `desktop/Cargo.toml` and `Cargo.lock`;
  - a `## vX.Y.Z (date)` section in `CHANGELOG.md`.
- After the merge, tag the merge commit and push the tag:

  ```sh
  git fetch origin
  git tag vX.Y.Z origin/main
  git push origin vX.Y.Z
  ```

- The **Release** workflow then does the rest:
  - It checks that the tag is on `main`, that every version matches the tag, and that
    the changelog has a section for it.
  - It runs CI and builds the Linux packages on the tag.
  - It publishes the GitHub release with every file, `SHA256SUMS`, and the changelog
    section as the notes.
  - It starts **Publish to crates.io**.
  - It mirrors the published DEB and RPM packages when Cloudsmith is configured.
- If a job fails by chance (a flaky test, a lost runner), re-run the failed jobs. A draft
  release that a failed try left is replaced.
- For a dry run, run **Release** by hand from `main`. It makes and checks every file of
  the current version and keeps them as the `release-files` artifact. It publishes
  nothing.

### crates.io

- A stable release publishes the `podbag` CLI and library to crates.io.
- The workflow checks out the release tag and requires its Cargo version to match.
- The `crates-io` environment uses
  [Trusted Publishing](https://crates.io/docs/trusted-publishing).
- To publish an existing stable release, run **Publish to crates.io** from `main` in
  GitHub Actions and enter the release tag.

### Cloudsmith

Podbag Desktop packages for Debian, Ubuntu and Fedora can be mirrored to a public
Cloudsmith Open Source repository. Set the following GitHub Actions repository variables.

- `CLOUDSMITH_WORKSPACE` is the Cloudsmith workspace slug.
- `CLOUDSMITH_REPOSITORY` is the public package repository slug.
- `CLOUDSMITH_SERVICE_SLUG` is the publishing service account slug.

[Configure GitHub Actions OIDC](https://docs.cloudsmith.com/authentication/setup-cloudsmith-to-authenticate-with-oidc-in-github-actions)
for that service account and restrict it to this repository's tagged Release workflow.
Give it permission to upload to the target repository and add the attribution required
by the [Cloudsmith Open Source policy](https://docs.cloudsmith.com/resources/open-source-hosting-policy).

The Release workflow uploads the DEB and RPM packages from the published tag after
checking them against its `SHA256SUMS`. To retry an interrupted upload, rerun the failed
job. The upload tags each package with its release checksum so retries can recognize
previous uploads even when Cloudsmith has signed the RPM.

## Translations

- `README.md` is the source. `README.<language>.md` files follow it.
- When you change `README.md`, say so in the pull request, so that the translations can
  follow.
- The website's words are in the [podbag-page](https://github.com/SteelCrab/podbag-page)
  repository, in `site/i18n/<language>.json`.
- The words in the layers-and-files picture are in `dev/docs/storage.py` (`TEXT`).

## Website

- The website lives in its own repository:
  [SteelCrab/podbag-page](https://github.com/SteelCrab/podbag-page).
- When it builds, it takes these from this repository:
  - the pictures (`docs/images`) and the videos (`docs/media`),
  - `install.sh`, which https://podbag.dev/install.sh serves,
  - the version (`Cargo.toml`) and the picture texts (`dev/docs/storage.py`).
- A change to those files reaches the site at its next deploy: once a day, or by hand.
- The pictures come from the scripts in `dev/docs/` and from `dev/bench/charts.py`. Run the
  script again after you change one.
- The old address https://steelcrab.github.io/podbag/ sends visitors to podbag.dev
  (`dev/pages/`, `.github/workflows/pages.yml`).

## License

By contributing, you agree that your work is licensed under the Apache License 2.0.
