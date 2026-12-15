# Building podbag from source

## Contents

- [What you need](#what-you-need)
- [Linux](#linux)
  - [Quick build](#quick-build)
  - [Static build](#static-build)
  - [Linux desktop packages](#linux-desktop-packages)
- [Android](#android)
- [macOS](#macos)
  - [macOS desktop app and release files](#macos-desktop-app-and-release-files)
- [Windows](#windows)
  - [Windows desktop installer](#windows-desktop-installer)
- [Check your build](#check-your-build)

## What you need

- [Rust](https://rustup.rs), stable.
- A C compiler. The TLS library (ring) has some C code.
- The source:

  ```sh
  git clone https://github.com/SteelCrab/podbag
  cd podbag
  ```

## Linux

### Quick build

```sh
cargo build --release
sudo install -m 0755 target/release/podbag /usr/local/bin/podbag
```

- The program uses the system's glibc. Release files use the `-linux-glibc` suffix
  and are built on Debian 12.
- `cargo install podbag` gives the same program from crates.io.

### Static build

- Release files use the `-linux-musl` suffix. The existing `-linux` filenames
  also provide this static build.

```sh
sudo apt-get install musl-tools                  # Debian and Ubuntu
rustup target add x86_64-unknown-linux-musl      # on arm64: aarch64-unknown-linux-musl
CC_x86_64_unknown_linux_musl=musl-gcc cargo build --release --target x86_64-unknown-linux-musl
```

- The program is `target/x86_64-unknown-linux-musl/release/podbag`.
- It needs no other library. It runs on Linux 5.12 or later.

### Linux desktop packages

#### Install a package

- Download the package for your system and `SHA256SUMS` from the
  [release](https://github.com/SteelCrab/podbag/releases/latest). On Arch Linux ARM
  choose `aarch64`. On Arch Linux choose `x86_64`. Check the file with
  `sha256sum --check --ignore-missing SHA256SUMS` in the download directory.
- For a build of `main`, download an artifact from
  [Linux desktop packages](https://github.com/SteelCrab/podbag/actions/workflows/desktop-packages.yml)
  and extract the ZIP. Choose `podbag-desktop-arch-arm64` or `podbag-desktop-arch-amd64`
  for Arch, or `podbag-desktop-arm64` or `podbag-desktop-amd64` for Debian and Fedora.
- On Arch, replace `0.6.1-1` in the example below with the version and package
  release from the downloaded filename. For upgrades, specify only the new file.

```sh
sudo apt install ./podbag-desktop_*.deb     # Debian 12 or compatible Ubuntu
sudo dnf install ./podbag-desktop-*.rpm     # Fedora 44
sudo pacman -U ./podbag-desktop-0.6.1-1-"$(uname -m)".pkg.tar.zst  # Arch Linux ARM or Arch Linux
```

- Open **Podbag Desktop** from the applications menu.
- The package includes the engine that the GUI uses.
- On Arch, check the bundled version with `/usr/lib/podbag-desktop/podbag --version`.
- Remove it with `sudo pacman -R podbag-desktop`, `sudo apt purge podbag-desktop`
  or `sudo dnf remove podbag-desktop`.
  This also removes the `/usr/local/bin/podbag` link that the app made.

#### Build the packages

- On Debian 12, install Rust, nFPM, jq, a C compiler, pkg-config and libgtk-3-dev.
- Run `desktop/linux/package.sh` on the target architecture. It builds the engine and
  the app with its tray item (`--features podbag-desktop/linux-tray`).
- The packages are in `packages/` in Cargo's target directory.
- The app links GTK 3. When it starts, it loads libayatana-appindicator, xkbcommon, the
  X11 or Wayland client libraries, and EGL or Vulkan. The packages depend on them.
  A GPU driver draws the window: Mesa, or the driver of the GPU's vendor.

#### Build the Arch package

Use an Arch host with `base-devel` on the target architecture. The PKGBUILD takes
the files from the matching local nFPM RPM so all three packages ship the same
binaries, launcher, icons and completions. It does not run RPM scripts.
From the repo root, with the RPM in `target/packages/`, run as a regular user:

```sh
work=$(mktemp -d)
cp desktop/linux/arch/* target/packages/*."$(uname -m)".rpm "$work/"
export PODBAG_VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' desktop/Cargo.toml)
cd "$work"
makepkg --nodeps
```

The `.pkg.tar.zst` is in `$work`. The build skips runtime dependency checks.
CI installs the package and its dependencies with `pacman -U` in a fresh Arch
container and opens the installed desktop entry under Xvfb.

## Android

- The CLI for 64-bit ARM devices with Android 7.0 (API 24) or later.
- It has the image commands. To run containers, use the Linux build.
- Install the [Android NDK](https://developer.android.com/ndk/downloads). Set
  `ANDROID_NDK_HOME` to its folder.
- Run from the repository root:

```sh
rustup target add aarch64-linux-android
# On macOS (including Apple silicon), use darwin-x86_64 instead of linux-x86_64.
export PATH="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin:$PATH"
cargo build --locked --release --target aarch64-linux-android --bin podbag
```

- Check the program on a connected device:

```sh
adb push target/aarch64-linux-android/release/podbag /data/local/tmp/podbag
adb shell chmod 755 /data/local/tmp/podbag
adb shell /data/local/tmp/podbag --version
```

## macOS

macOS support requires Apple Silicon. Containers run in an arm64 Linux VM.

1. **Build the VM guest** (a Linux kernel and podbag) on arm64 Linux.
   [lima](https://lima-vm.io) runs that Linux VM on the Mac:

   ```sh
   dev/vm.sh up                              # create the podbag-dev VM (once)
   dev/vm.sh run dev/macos/build-guest.sh    # writes target/vm
   ```

   - The first build compiles a Linux kernel. It takes a while.
   - The guest contains the SwarmKit node, a Go program. `dev/vm.sh up` installs the Go
     version that `swarmkit/go.mod` names.
   - `target/vm/arch` names the guest's CPU.
   - You can also download the `podbag-vm-guest-aarch64` artifact from a
     [CI run](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml)
     and extract it into `target/vm`.

2. **Build the program** with the guest in it:

   ```sh
   cargo build --release --features embed-guest
   ```

   - The build stops if the guest is for another CPU.

3. **Sign it.** A program that starts VMs needs the virtualization entitlement:

   ```sh
   dev/macos/sign.sh target/release/podbag
   ```

### macOS desktop app and release files

- Build the guest first (step 1).
- `desktop/bundle-macos.sh release --with-cli` builds `podbag.app` with the CLI in it.
- `dev/macos/release-files.sh` builds the release files for Apple Silicon in
  `target/release-files`: `podbag-aarch64-macos`, `podbag-desktop-aarch64-macos.dmg` (installs
  by drag and drop) and `podbag-desktop-aarch64-macos.zip` (for the app's own updates).
  CI uses the same script.
- The files are ad-hoc signed and not notarized. `install.sh` downloads with curl, so
  macOS opens what it installs. A copy downloaded in a browser needs Open Anyway once:
  [Open it the first time on macOS](../README.md#open-it-the-first-time-on-macos).
- More: [Build the desktop app](usage.md#build-the-desktop-app).

## Windows

- podbag.exe runs a static Linux podbag in WSL 2. A build needs both.

1. **Get the static Linux program** for the same CPU:
   - build it on Linux (see [Static build](#static-build)), or
   - download `podbag-x86_64-linux-musl` or `podbag-aarch64-linux-musl` from a
     [release](https://github.com/SteelCrab/podbag/releases).

2. **Build podbag.exe** with it:

   ```powershell
   $env:PODBAG_LINUX_BIN = "C:\path\to\podbag-x86_64-linux-musl"
   cargo build --release --features embed-linux
   ```

- On a Mac or on Linux, `--target x86_64-pc-windows-gnu` cross-compiles. It needs
  `mingw-w64`.

### Windows desktop installer

#### Install the MSI

- Each release from v0.3.0 has an MSI for x86_64 and ARM64:
  [GitHub release](https://github.com/SteelCrab/podbag/releases).
- A build of `main` is an installer artifact of
  [CI](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml).
- Install the MSI and open **Podbag Desktop** from the Start menu.
- It replaces an installed Podbag Desktop in place, also one from v0.3.2 or earlier.
- Enable WSL 2 to run containers.

#### Build the MSI

- On Windows x86_64 or ARM64, build the CLI with the Linux engine for the same CPU.
- Use a native Rust toolchain for that CPU.
- Install the Visual Studio C++ build tools for your CPU and the .NET SDK 8 or later.
  The script installs WiX 6.0.2 into `target/wix`.
- Run from the repository root (`-Arch aarch64` on ARM64):

```powershell
New-Item -ItemType Directory -Force target/windows-engine | Out-Null
Copy-Item target/release/podbag.exe target/windows-engine/podbag.exe
cargo build --locked --release -p podbag-desktop
./desktop/windows/build-msi.ps1 -Arch x86_64
```

- The MSI is `target/msi/podbag-desktop-<arch>-windows.msi`. It includes the GUI and
  its matching CLI. The script checks the values that let it replace an earlier install.
- `desktop/windows/test-installed.ps1` installs it, opens the app and removes it. Run it
  only on a computer you can reset, such as a CI runner.
- CI publishes the tested MSI as `podbag-desktop-x86_64-windows` or
  `podbag-desktop-aarch64-windows`. The ARM64 one runs natively on Windows on Arm.

## Check your build

- `podbag --version` prints the version.
- `podbag check` (Linux) lists what the system still needs.
- To run the tests, see [CONTRIBUTING.md](../CONTRIBUTING.md#test).
