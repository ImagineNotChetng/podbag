# How podbag works

This page compares podbag with Docker Engine, and with the tools that bring Docker to a
Mac. The numbers come from [benchmarks.md](benchmarks.md) and
[benchmarks-msa.md](benchmarks-msa.md).

## Contents

- [Processes](#processes)
  - [Docker Engine](#docker-engine)
  - [podbag](#podbag)
  - [The Docker API](#the-docker-api)
- [Image storage: layers and files](#image-storage-layers-and-files)
  - [Layers](#layers)
  - [Files](#files)
  - [Keeping files right](#keeping-files-right)
  - [Example](#example)
- [Networks](#networks)
- [On macOS and Windows](#on-macos-and-windows)
  - [Other tools on a Mac](#other-tools-on-a-mac)
  - [podbag on a Mac](#podbag-on-a-mac)
  - [podbag on Windows](#podbag-on-windows)
- [Where podbag is behind](#where-podbag-is-behind)

<picture><source media="(prefers-color-scheme: dark)" srcset="images/architecture-dark.svg"><img alt="Docker Engine and podbag on Linux: processes and image storage" src="images/architecture-light.svg"></picture>

## Processes

### Docker Engine

- Docker is a client and two daemons.
- The `docker` command sends each request to `dockerd`, over `/var/run/docker.sock`.
- `dockerd` passes it to `containerd`, over gRPC.
- `containerd` starts one `containerd-shim` process for each container.
- The shim uses `runc` to set the container up.
- Both daemons run all the time, with or without containers.

### podbag

- podbag is one program, with no daemon.
- The `podbag` command is the engine. It sets up each container itself (namespaces,
  cgroups, seccomp), and then returns.
- One small **keeper** per user (about 2 MiB) watches the containers in the background:
  - it writes their logs,
  - it answers `stop`, `kill` and `wait`,
  - it starts with the first container and stops 10 seconds after the last one.
- A container in the foreground has a small helper process of its own.
- With no container, nothing runs.

### The Docker API

- `podbag system service` serves the Docker Engine API on a socket, for the `docker` CLI,
  Compose and buildx.
- Containers do not depend on it.
- It stops after one minute without a client. With systemd, it can start on the first
  connection.

## Image storage: layers and files

<picture><source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="images/storage-tall-dark.svg"><source media="(max-width: 600px)" srcset="images/storage-tall-light.svg"><source media="(prefers-color-scheme: dark)" srcset="images/storage-dark.svg"><img alt="Animation. Two images share most of their files. As layers, a layer is kept once only when it is the same; image B&#x27;s top layer differs by one file, so spring.jar and jackson.jar are stored again: 8 files. podbag stores each file once: 6 files. Measured with 8 Spring services in 2 releases: 2,970 MiB on disk with layers (Docker), 902 MiB with podbag." src="images/storage-light.svg"></picture>

### Layers

- An image is a list of layers. A layer is a tar archive of the files it adds or changes.
- Layer stores (Docker, Podman, OrbStack, Colima, Kiri) unpack each layer into a folder of
  its own, and keep it whole.
- When one file changes, or an image is built again, the new layer is stored whole again.
- So a file that is in two layers is kept twice, and read into memory twice.
- Docker and Kiri also keep the compressed layers.

### Files

- podbag splits each layer into files, and keeps each file once. A file is the same when
  its content, owner, mode and extended attributes are the same.
- An image is a list of paths that point to these files.
- As root, podbag mounts an image with composefs: an EROFS image of the folder tree, over
  the shared files.
- Without root, it makes a tree of hard links.
- Two containers that read the same file read the same inode, so the kernel caches it once.

### Keeping files right

- Each path keeps its own modification time, from the layer:
  - EROFS gives each path its time; the contents still come from the one shared file,
  - hard links share one time, so in a tree a path whose time differs gets a copy (a
    rebuilt image whose files got new times shares less without root). When no tree
    links a stored file any more, garbage collection puts such a copy in its place.
- Crontabs get an inode of their own: cron skips a crontab with more than one link.
- The data reaches the disk (`syncfs`) before a layer's index or an image's tree gets its
  name. A crash can still cut short a file that was just written: the next pull that
  reads the file checks the stored size, and writes a short file again in the same inode.
- `podbag system verify` hashes every stored file, for damage of any other kind.
- Overlay mounts turn the inode index off, so a write to one path never shows at another
  path that shares its inode.

### Example

Eight Spring services in two releases. The second release was built again on a newer
base, with the same jars:

| | podbag | Podman | Docker | Kiri |
|---|---|---|---|---|
| Disk for both releases | 903 MiB | 1783 MiB | 2970 MiB | 2960 MiB |
| Page cache to start their 16 services | 342 MiB | 971 MiB | 983 MiB | 964 MiB |

- podbag as root, with composefs, from
  [benchmarks-msa.md](benchmarks-msa.md). Without root it took 1473 MiB and 685 MiB: there
  the files are hard links, which share their inode's time, and the second release's jars
  have new times.

- Downloads stay the same: registries serve layers, and podbag downloads them whole before
  it splits them into files. `podbag pull` shows, for each layer it downloads, how many
  bytes of its files were stored already: what a pull of only the missing files could
  skip.
- Pushes: a layer that the registry does not have already is written again from its
  files, so it gets a new digest, as with `docker save`. A layer that came from the same
  registry is mounted there, not sent.

## Networks

- As root:
  - containers connect to a Linux bridge (`podbag0` for the default network),
  - podbag writes its firewall rules to nftables itself, over netlink.
- Without root:
  - each user's containers share a network namespace,
  - `pasta` connects it to the host.
- A short-lived helper makes live changes to secondary bridge attachments. It holds the
  container and network locks while changing the Linux interface and saved settings.
  A failed change rolls back before addresses become available to other containers.
- With embedded DNS enabled, each bridge container's shim serves UDP and TCP on that
  container's loopback interface. It reads the caller's active memberships under the
  network lock and forwards other queries through the container's network.

## On macOS and Windows

### Other tools on a Mac

- Docker Desktop, OrbStack and Colima run Docker Engine, daemons included, in a Linux VM.
- Six minutes after the last container, they still held 0.8 to 1.5 GiB of the Mac's
  memory.

### podbag on a Mac

- podbag runs a small VM of its own: Virtualization.framework, Linux 6.18, with podbag as
  the VM's first process.
- The first command starts the VM in about half a second.
- The VM powers off 60 seconds after the last container.
- A standby process (under 2 MiB) keeps the docker socket open, and starts the VM for the
  next client.
- Six minutes after the last container, podbag held 1.7 MiB.

### podbag on Windows

- `podbag.exe` runs the Linux engine in a WSL 2 distribution of its own.
- This is experimental: see [usage.md](usage.md#windows-experimental).

## Where podbag is behind

- **Pulls.** Kiri unpacks a layer only when a container first uses it, so its pulls are
  faster. A pull plus the first start take about the same time: 6.9–7.4 s for podbag and
  7.5 s for Kiri, in the Spring benchmark.
- **Waking up on a Mac.** The first command after the VM powered off takes about 0.6 s
  (Kiri: 0.3 s).
- **docker run on a Mac.** 14.4 ms (Kiri: 11.8 ms).
- **Kubernetes.** The CRI is new. Pods have no user namespaces yet: see
  [usage.md](usage.md#kubernetes).
- **Builds.** podbag builds Dockerfiles itself, with the classic builder's features. For
  BuildKit's (`RUN --mount`, secrets, other platforms), use buildx.
- **Docker API.** Swarm mode has one manager and can assign services to enrolled SSH
  workers. Engine plugins are unsupported.
- **Windows.** Not yet tried on a Windows machine.
