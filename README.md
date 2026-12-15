# podbag

<img src="desktop/icons/128x128.png" alt="podbag" width="120" align="right">

A container engine with no daemon, in one static binary.
It stores images file by file: a file that many images share is kept once.
Use the command line or [Podbag Desktop](#podbag-desktop).

[![CI](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml/badge.svg)](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/SteelCrab/podbag)](https://github.com/SteelCrab/podbag/releases/latest)
[![crates.io](https://img.shields.io/crates/v/podbag)](https://crates.io/crates/podbag)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![Website](https://img.shields.io/badge/website-podbag.dev-2a78d6)](https://podbag.dev)

**English** · [한국어](README.ko.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md) · [Filipino](README.fil.md) · [Español](README.es.md) · [Tiếng Việt](README.vi.md) · [Русский](README.ru.md)

<a href="https://podbag.dev/#intro"><img src="docs/images/petclinic-intro-en.jpg" alt="Play the Podbag introduction. Two releases share one JAR file." width="800"></a>

[Watch the Podbag introduction (1:42)](https://podbag.dev/#intro) · [MP4 on GitHub](docs/media/petclinic-intro-en.mp4)

## Contents

- [Features](#features)
- [Podbag Desktop](#podbag-desktop)
- [Install](#install)
- [Use](#use)
- [Benchmarks](#benchmarks)
- [Compared with other tools](#compared-with-other-tools)
- [Documentation](#documentation)
- [Contributing](#contributing)
- [License](#license)

## Features

- **File sharing across images.** Identical files in different layers can share both disk space and the Linux page cache.
- **On-demand Linux engine.** One process watches a user’s containers. It exits when the last container stops and the idle timeout expires.
- **Automatic VM shutdown on macOS.** The Linux VM shuts down after 60 idle seconds by default. The next container command starts it again.
- **Kubernetes node runtime (`v0.2.0`).** On Linux, `podbag cri serve` lets the kubelet run pods directly with Podbag.
- **Migration between engines (`v0.2.0`).** Copy images, volumes and stopped containers between Docker-compatible engines. The source stays in place.

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/images/storage-tall-dark.svg"><source media="(max-width: 600px)" srcset="docs/images/storage-tall-light.svg"><source media="(prefers-color-scheme: dark)" srcset="docs/images/storage-dark.svg"><img alt="Animation. Two images share most of their files. As layers, a layer is kept once only when it is the same; image B&#x27;s top layer differs by one file, so spring.jar and jackson.jar are stored again: 8 files. podbag stores each file once: 6 files. Measured with 8 Spring services in 2 releases: 2,970 MiB on disk with layers (Docker), 903 MiB with podbag." src="docs/images/storage-light.svg"></picture>

## Podbag Desktop

Manage containers, images, volumes and networks on Linux and macOS. Windows support is experimental and requires WSL 2. Start, stop or restart a container from the list. Open it to follow its logs.

![Podbag Desktop showing three running and two stopped sample containers, their images and published ports](docs/images/desktop-containers-en.png)

[Install Podbag Desktop](#install) or [build it from source](docs/usage.md#build-the-desktop-app).

## Install

### Podbag Desktop (recommended)

Get the package for your system from the [latest release](https://github.com/SteelCrab/podbag/releases/latest).

- **Linux (x86_64, arm64).** Install the `.deb` on Debian or Ubuntu, the `.rpm` on Fedora, or the [`.pkg.tar.zst`](docs/build.md#install-a-package) on Arch Linux or Arch Linux ARM. The package includes the engine.
- **NixOS (x86_64, arm64).** Enable the CLI and optional Desktop in your [NixOS configuration](docs/usage.md#nixos).
- **macOS (Apple Silicon).** Open `podbag-desktop-aarch64-macos.dmg`. Drag `podbag` to the Applications folder, then open it from there. The first time, allow it once: [Open it the first time on macOS](#open-it-the-first-time-on-macos).
- **Windows (x86_64, ARM64, experimental).** Run the `.msi` for your CPU. If the release has no MSI, get it from a successful [CI run](https://github.com/SteelCrab/podbag/actions/workflows/ci.yml?query=branch%3Amain). Enable WSL 2 to run containers.

The app includes the CLI. When the terminal has no `podbag`, the app offers to install the `podbag` command. The command uses the app's CLI, so it is updated with the app.

### Open it the first time on macOS

podbag is not notarized by Apple. So macOS blocks an app or a CLI that a browser downloaded, until you allow it once.

1. Open `podbag` from the Applications folder. macOS says it cannot check podbag for malicious software. Click **Done**.
2. Open **System Settings > Privacy & Security**. Next to the message about `podbag`, click **Open Anyway**, and confirm with your password.

To skip these steps, install from the terminal. Files that `curl` downloads are not blocked.

```sh
curl -fsSL https://podbag.dev/install.sh | PODBAG_DESKTOP=1 sh   # Podbag Desktop
curl -fsSL https://podbag.dev/install.sh | sh                    # the CLI only
```

### CLI on Linux (x86_64, arm64) and macOS (Apple Silicon)

```sh
curl -fsSL https://podbag.dev/install.sh | sh
podbag --version
```

The installer checks the release’s SHA-256 checksum and installs the CLI in `/usr/local/bin`. Run it again to update.

Linux needs kernel 5.12 or later and cgroup v2. Run `podbag check` to see which prerequisites are missing. For rootless bridge networking, check the `uidmap` and `passt` packages. [Linux requirements](docs/usage.md#requirements-on-linux)

| Linux CLI | x86-64 | ARM64 |
| --- | --- | --- |
| glibc (built on Debian 12) | `podbag-x86_64-linux-glibc` | `podbag-aarch64-linux-glibc` |
| musl (static) | `podbag-x86_64-linux-musl` | `podbag-aarch64-linux-musl` |

The install script uses the static musl build. For the files with explicit libc suffixes in v0.5.2, use `SHA256SUMS-linux`.

For a manual installation, download the binary for your OS and CPU and verify it against `SHA256SUMS`. Make it executable with `chmod +x`. On a Mac, also run `xattr -d com.apple.quarantine` on it. [Release downloads](https://github.com/SteelCrab/podbag/releases/latest)

### CLI on Windows (experimental)

Enable WSL 2 with `wsl --install` in an administrator PowerShell window and restart Windows. Download `podbag-x86_64-windows.exe` or `podbag-aarch64-windows.exe` for your CPU. Compare its SHA-256 hash with `SHA256SUMS`, then rename it to `podbag.exe`. [Release downloads](https://github.com/SteelCrab/podbag/releases/latest)

```powershell
.\podbag.exe run --rm alpine echo hello
```

### Shell completions

Type `podbag vol` and press Tab to complete `volume`. Tab also completes nested commands and options, such as `podbag volume cr` and `podbag volume create --dri`.

The CLI installer installs rules for Bash, Zsh and Fish under the installation prefix when the CLI directory is named `bin`. Linux Desktop packages and the macOS Desktop terminal-command installer also register these shells. Open a new terminal. Bash uses the bash-completion loader. Zsh uses `compinit`.

For a manual installation or an existing Desktop installation, add the line for your shell to its startup file.

| Shell | Startup file | Line to add |
| --- | --- | --- |
| Bash | `~/.bashrc` | `source <(podbag completions bash)` |
| Zsh | `~/.zshrc`, after `compinit` | `source <(podbag completions zsh)` |
| Fish | Fish's `config.fish` | `podbag completions fish \| source` |
| PowerShell | `$PROFILE` | `podbag completions powershell \| Out-String \| Invoke-Expression` |
| Elvish | Elvish's `rc.elv` | `eval (podbag completions elvish \| slurp)` |
| Nushell | Nushell's `config.nu` | `source podbag.nu` |

For Nushell, first run `podbag completions nushell | save --force ($nu.default-config-dir | path join podbag.nu)`. Run it again after upgrading the CLI.

For Tcsh, Xonsh, Oil/OSH or Windows Cmd with Clink, install Carapace. Run `carapace --help` to find its specs directory. Save the output of `podbag completions carapace` there as `podbag.yaml`, then enable Carapace in the shell. Regenerate the file after upgrading. [Carapace shell setup](https://carapace-sh.github.io/carapace-bin/setup.html)

Other line editors can read the same candidates as JSON. For example, after loading the Carapace spec, `carapace podbag export podbag volume cr` returns `create`.

### Other installation options

- **Cargo on Linux.** Run `cargo install --locked podbag` to install the published CLI.
- **Build from source.** Build the CLI and Podbag Desktop with Rust. [Build guide](docs/build.md)

## Use

### Run a container

This prints `hello` and removes the container when it exits.

```sh
podbag run --rm alpine echo hello
```

Run nginx on port 8080, send a request and check the access log.

```sh
podbag run -d --name web -p 8080:80 nginx:alpine
podbag ps
curl -I http://localhost:8080/
podbag logs web
podbag exec web nginx -v
podbag stop web && podbag rm web
```

### Docker CLI and Compose

Linux with a non-root user and `XDG_RUNTIME_DIR` set

```sh
podbag system service &
podbag_socket="unix://$XDG_RUNTIME_DIR/podbag/docker.sock"
```

macOS

```sh
podbag vm start
podbag_socket="unix://$HOME/.podbag/run/docker.sock"
```

Once the socket is set, run these commands from a project whose `compose.yaml` uses published images.

```sh
docker --host "$podbag_socket" ps
docker --host "$podbag_socket" compose up -d
docker --host "$podbag_socket" compose down
```

### Copy an image from Docker (`v0.2.0`)

Start both engines. If Docker has a local `alpine:latest` image, copy it into Podbag with Podbag CLI v0.2.0 or later.

```sh
podbag migrate --from docker --to podbag image alpine:latest
```

[Migration guide](docs/usage.md#migrate-between-engines-or-kubernetes-clusters) · [Command reference](docs/usage.md)

## Benchmarks

<img src="docs/images/perf.svg" alt="How podbag compares with Docker, Podman and Kiri on one Linux VM: a container starts in 5.9 ms (Docker 73.7 ms); 100 containers hold 109 MiB (Docker 576 MiB); nothing runs with no containers (Docker 202 MiB); 8 Spring services in 2 releases take 903 MiB of disk (Docker 2,970 MiB) and 342 MiB of page cache (Docker 983 MiB). With a kind cluster, the engine&#x27;s processes hold 7.2 MiB (Docker 200 MiB). As a Kubernetes node&#x27;s runtime with 30 pods, its processes hold 6.7 MiB (containerd 277 MiB)." width="800">

<sub>The same comparison as a video: [perf.mp4](docs/media/perf.mp4).</sub>

<img src="docs/images/kind.svg" alt="kind on podbag: with a one-node kind cluster, the engine&#x27;s processes hold 7.2 MiB (Docker 200 MiB); its start fills 1,402 MiB of page cache (Docker 1,841 MiB); the store takes 1,907 MiB (Docker 2,240 MiB)." width="800">

<sub>The kind benchmark as a video: [kind.mp4](docs/media/kind.mp4).</sub>

<table>
<tr>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/start-dark.svg"><img alt="Start a container, median ms: podbag root 5.9, Kiri 9.8, Podman 56.9, Docker 73.7" src="docs/images/start-light.svg"></picture></td>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/memory-dark.svg"><img alt="Memory for 100 containers, MiB: podbag root 109, Kiri 120, Podman 217, Docker 576" src="docs/images/memory-light.svg"></picture></td>
</tr>
<tr>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/disk-dark.svg"><img alt="Disk for 8 Spring services in 2 releases, MiB: podbag root 903, Podman 1783, Kiri 2960, Docker 2970" src="docs/images/disk-light.svg"></picture></td>
<td><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/cache-dark.svg"><img alt="Page cache of 16 Spring services, MiB: podbag root 342, Kiri 964, Podman 971, Docker 983" src="docs/images/cache-light.svg"></picture></td>
</tr>
</table>

- Medians on one Linux VM: 4 CPUs, 3.8 GiB, arm64.
- Versions: podbag 0.4.1, Podman 5.7.0, Docker 29.1.3, Kiri 0.2.1.
- All numbers and how they were measured: [docs/benchmarks.md](docs/benchmarks.md) and
  [docs/benchmarks-msa.md](docs/benchmarks-msa.md).
- As a Kubernetes node's runtime under k3s, with 30 pods: 2 processes in 6.7 MiB, against
  containerd's 63 (277 MiB) and CRI-O's 32 (85 MiB): [docs/benchmarks-k8s.md](docs/benchmarks-k8s.md).
- With a local kind cluster of one node: podbag's processes hold 7.2 MiB, against Kiri's
  8.4 MiB, Podman's 18.0 MiB and Docker's 199.7 MiB: [docs/benchmarks-kind.md](docs/benchmarks-kind.md).

## Compared with other tools

| | podbag | Docker | OrbStack | Colima | Kiri |
|---|---|---|---|---|---|
| Runs on | Linux, macOS (Apple Silicon), Windows¹ | Linux; macOS and Windows with Docker Desktop | macOS | macOS, Linux | Linux, macOS, Windows |
| Runs in the background | nothing once the last container ends (Mac: a 2 MiB standby) | `dockerd`, `containerd`, a shim per container | a Linux VM with Docker Engine | a Lima VM with Docker or containerd | a daemon; on macOS and Windows a small VM |
| Image storage | files, each kept once | layers | layers | layers | layers, unpacked when first used |
| Mac: `docker run` start, median² | 14.4 ms | 97.4 ms | 90.4 ms | 73.6 ms | 11.8 ms |
| Mac: memory 6 minutes after the last container² | 1.7 MiB | 950 MiB | 795 MiB | 1.54 GiB | 12 MiB |
| License | Apache-2.0 | Apache-2.0; Docker Desktop is paid for larger companies | proprietary | MIT | Apache-2.0 |

¹ Experimental. ² Measured on one Mac, with Docker Desktop for Docker:
[docs/benchmarks.md](docs/benchmarks.md).

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/architecture-dark.svg"><img alt="Docker Engine: the docker CLI talks to dockerd, which talks to containerd, which starts a shim per container; images are layers. podbag: the command creates each container itself, a keeper per user watches them while they run; images are files, each kept once." src="docs/images/architecture-light.svg"></picture>

- How the parts fit, and where podbag is still behind: [docs/architecture.md](docs/architecture.md).

## Documentation

- [Usage](docs/usage.md): commands, volumes, networks, limits, Docker API, TUI and GUI, macOS, Windows.
- [Architecture](docs/architecture.md): how podbag differs from Docker.
- [Build from source](docs/build.md): Linux, macOS, Windows.
- [Benchmarks](docs/benchmarks.md) and the [Spring microservices benchmark](docs/benchmarks-msa.md).
- [Benchmark: a local Kubernetes cluster with kind](docs/benchmarks-kind.md): what the tool itself adds to a local one-node kind cluster.
- [Benchmarks: a Kubernetes node](docs/benchmarks-k8s.md): podbag as a Kubernetes node's container runtime, against containerd and CRI-O.

## Contributing

- Issues and pull requests are welcome.
- See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[Apache License 2.0](LICENSE)
