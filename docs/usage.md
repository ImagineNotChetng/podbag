# Using podbag

The [README](../README.md) shows how to install podbag. This page shows what it can do.

## Contents

- [Commands](#commands)
- [Coding task sandboxes](#coding-task-sandboxes)
- [How containers run](#how-containers-run)
  - [Forward container logs](#forward-container-logs)
  - [No daemon](#no-daemon)
  - [The keeper](#the-keeper)
  - [Isolation](#isolation)
  - [Restart policies](#restart-policies)
  - [Health checks](#health-checks)
- [Images](#images)
  - [Storage](#storage)
  - [How a container sees its image](#how-a-container-sees-its-image)
  - [File times and links](#file-times-and-links)
  - [Damaged files](#damaged-files)
  - [Choose the method](#choose-the-method)
  - [Compression](#compression)
  - [Import and history](#import-and-history)
- [Registries](#registries)
  - [Log in and out](#log-in-and-out)
  - [Pull and push](#pull-and-push)
  - [How a push works](#how-a-push-works)
  - [Registry proxies](#registry-proxies)
- [Builds](#builds)
  - [Build an image](#build-an-image)
  - [How the steps work](#how-the-steps-work)
  - [Dockerfiles](#dockerfiles)
  - [The cache](#the-cache)
  - [commit, export and diff](#commit-export-and-diff)
  - [Managed BuildKit](#managed-buildkit)
  - [Classic builder limits](#classic-builder-limits)
- [Checks](#checks)
  - [podbag info](#podbag-info)
  - [podbag check](#podbag-check)
  - [podbag check-image](#podbag-check-image)
  - [Clear errors](#clear-errors)
- [Volumes](#volumes)
  - [NFS volumes](#nfs-volumes)
  - [Unix-socket volume drivers](#unix-socket-volume-drivers)
- [Limits and security](#limits-and-security)
  - [Options](#options)
  - [Memory budget](#memory-budget)
  - [Where the cgroups are](#where-the-cgroups-are)
  - [Security defaults](#security-defaults)
  - [--privileged](#--privileged)
- [Watch and change containers](#watch-and-change-containers)
  - [stats](#stats)
  - [top](#top)
  - [pause and unpause](#pause-and-unpause)
  - [rename](#rename)
  - [update](#update)
- [Networks](#networks)
  - [Options](#options-1)
  - [Names and addresses](#names-and-addresses)
  - [Extra hosts and DNS](#extra-hosts-and-dns)
  - [host-gateway](#host-gateway)
  - [How it works](#how-it-works)
- [Docker API](#docker-api)
  - [Start it](#start-it)
  - [What works](#what-works)
  - [What does not work](#what-does-not-work)
  - [cp, save and load](#cp-save-and-load)
  - [Differences from Docker](#differences-from-docker)
  - [Docker Compose](#docker-compose)
  - [Builds with the docker CLI](#builds-with-the-docker-cli)
  - [buildx](#buildx)
- [TUI and GUI](#tui-and-gui)
  - [Terraform projects](#terraform-projects)
  - [Which engine they use](#which-engine-they-use)
  - [Migrate between engines or Kubernetes clusters](#migrate-between-engines-or-kubernetes-clusters)
  - [Dashboard operations from the CLI](#dashboard-operations-from-the-cli)
  - [podbag tui](#podbag-tui)
  - [podbag-desktop](#podbag-desktop)
  - [Build the desktop app](#build-the-desktop-app)
  - [What is hidden](#what-is-hidden)
- [Swarm mode](#swarm-mode)
  - [Run Nginx on one node](#run-nginx-on-one-node)
  - [Manage a mixed Swarm](#manage-a-mixed-swarm)
  - [Docker Engine nodes in the same Swarm](#docker-engine-nodes-in-the-same-swarm)
  - [When a node stops](#when-a-node-stops)
  - [Existing file-backed manager and Docker API](#existing-file-backed-manager-and-docker-api)
  - [Enroll a worker](#enroll-a-worker)
  - [Distribute replicas across workers](#distribute-replicas-across-workers)
  - [How it runs without a daemon](#how-it-runs-without-a-daemon)
  - [Networks and ports](#networks-and-ports)
  - [Secrets and configs](#secrets-and-configs)
  - [Limits of the file-backed manager](#limits-of-the-file-backed-manager)
- [Kubernetes](#kubernetes)
  - [Start it](#start-it-1)
  - [How pods run](#how-pods-run)
  - [Runtime handlers](#runtime-handlers)
  - [What works](#what-works-1)
  - [Security profiles](#security-profiles)
  - [Checkpoints](#checkpoints)
  - [What does not work](#what-does-not-work-1)
- [macOS](#macos)
  - [The VM](#the-vm)
  - [Commands and files](#commands-and-files)
  - [VM storage on macOS](#vm-storage-on-macos)
  - [File sharing](#file-sharing)
  - [Synchronized shares](#synchronized-shares)
  - [Registry logins](#registry-logins)
  - [Resources](#resources)
  - [The VM's network](#the-vms-network)
  - [docker CLI, Compose and buildx](#docker-cli-compose-and-buildx)
  - [Ports, disk and memory](#ports-disk-and-memory)
  - [Build it yourself](#build-it-yourself)
- [Windows (experimental)](#windows-experimental)
  - [Setup](#setup)
  - [How it works](#how-it-works-1)
  - [Limits](#limits)
- [Update podbag](#update-podbag)
  - [How it works](#how-it-works-2)
  - [Where podbag is installed](#where-podbag-is-installed)
  - [After the update](#after-the-update)
  - [Limits](#limits-1)
- [NixOS](#nixos)
- [Requirements on Linux](#requirements-on-linux)
- [AppArmor](#apparmor)

## Commands

```sh
podbag run alpine echo hello                 # pull the image if needed; the container stays
podbag run --rm -it alpine sh                # an interactive shell, removed when it ends
podbag run -d --name web nginx:alpine        # in the background
podbag run -d --restart on-failure:3 myjob   # start again when it fails
podbag run -m 512m --cpus 1.5 --pids-limit 200 alpine sh                  # limits
podbag run -v ./src:/work:ro -v pgdata:/var/lib/pg --tmpfs /run alpine sh # volumes
podbag volume create|ls|rm|inspect
podbag network create app                    # a network
podbag run -d --name db --network app alpine sleep 1d
podbag run -d --name api --network app -p 8080:80 nginx:alpine
podbag exec api ping -c1 db                  # containers find each other by name
podbag ps -a
podbag logs --tail 20 -f web                 # last 20 lines, then new output
podbag exec -it web sh
podbag stats --no-stream                     # CPU, memory, network and disk use
podbag top web                               # the container's processes
podbag pause web && podbag unpause web       # freeze and continue
podbag rename web front                      # a new name, also while it runs
podbag update -m 1g --restart always front   # new limits, at once and for later starts
podbag stop web && podbag rm web
podbag pull alpine | podbag images | podbag rmi alpine
podbag save -o app.tar myapp:1 && podbag load -i app.tar   # image archives
podbag login ghcr.io                         # log in to a registry (shared with docker login)
podbag tag myapp:1 ghcr.io/me/myapp:1 && podbag push ghcr.io/me/myapp:1
podbag search nginx                          # search Docker Hub
podbag build -t myapp:1 .                    # build an image from ./Dockerfile
podbag commit web web-snapshot:1             # a container's changes as an image
podbag diff web                              # the files a container changed
podbag export -o web.tar web                 # all its files as a tar
podbag run --rm --privileged alpine mount -t tmpfs none /mnt
podbag system df | podbag system prune -f
podbag system verify                         # check every stored file (exit code 1 if one is damaged)
podbag system compression idle               # turn on image compression (see Compression)
podbag system compress                       # compress images idle for 7 days (default; see Compression)
podbag system decompress myapp:1             # decompress an image now
podbag run --rootfs ./rootfs sh              # a plain folder instead of an image
podbag info                                  # engine, container and image summary
podbag check                                 # is this system ready? (exit code 1 if not)
podbag check-image myapp:1                   # programs that cannot run in the image
podbag system service &                      # the Docker API, for the docker CLI
podbag vm status                             # macOS and Windows: podbag's Linux VM
podbag tui                                   # containers, images, volumes and networks
podbag migrate --from docker --to podbag image myapp:1   # copy between engines
podbag engine list container                 # dashboard operations, as JSON
podbag kube list pod --context dev           # Kubernetes resources, with kubectl
podbag tutorial status                       # the volume and HTTP tutorial
podbag system docker use                     # point the docker command at podbag
podbag upgrade                               # update the CLI and installed Desktop
```

## Coding task sandboxes

`podbag sandbox` runs commands in a normal Podbag container with a private
writable workspace. Create one sandbox per task. Give each sandbox a different
name to run tasks concurrently.

```sh
podbag sandbox create --name agent-tests --image node:22 --workspace .
podbag sandbox exec agent-tests -- npm test
podbag sandbox stop agent-tests
podbag sandbox export agent-tests > agent-tests.tar
podbag sandbox rm agent-tests
```

- Ask a local coding agent, such as Codex, to use `podbag sandbox exec agent-tests --`
  for test commands. Each command starts in `/workspace`. Output streams to stdout and
  stderr, and Podbag returns the command's exit code. Use `--interactive` to pass stdin.
- Prepare the dependencies in the image if tests need them. The image needs `/bin/sh`
  and `sleep`. Podbag can pull the image during creation. The running sandbox has no
  network unless you create it with `--network`, which grants access through the
  Podbag bridge.
- The workspace is copied with its hidden files. Choose the directory deliberately
  and keep secrets outside it. Symbolic links are copied as links. The sandbox gets
  no host directory mounts, host environment variables, or host credential sockets.
- The default limits are one CPU, 1 GiB of memory, and 256 processes and threads.
  Adjust them with `--cpus`, `--memory`, and `--pids-limit`. The Linux engine needs
  cgroup v2 with the controllers available, including user delegation for rootless
  operation. The sandbox drops all capabilities and blocks gaining privileges.
- Stopping a sandbox keeps its files. Use `sandbox start` to resume it. Export after
  stopping to capture a stable copy. Inspect the archive before extracting the
  `workspace/` directory to a separate location. Removing the sandbox discards its
  private files without changing the source directory or the export. Use `rm --force`
  to stop and remove a running sandbox.
- The engine runs directly on Linux and inside the Podbag Linux VM on macOS. A Mac
  source directory must be shared with the VM so the CLI can read it for the copy.
  Each sandbox shares the Linux kernel with the engine and its other containers.
  Use a dedicated VM for code that requires a stronger isolation boundary.


### Sandboxes from Git commits

Use `--repo` to start from a committed tree in a local Git repository. The default
revision is `HEAD`. Pass `--ref` for another revision.

```sh
podbag sandbox branches --repo .
podbag sandbox create --name agent-git --image node:22 --repo . --ref main
podbag sandbox list
podbag sandbox exec agent-git -- npm test
podbag sandbox stop agent-git
podbag sandbox patch agent-git > agent-git.patch
podbag sandbox rm agent-git
git apply --check agent-git.patch
```

- Podbag caches the selected tree and base image together. Identical files with
  the same Git mode share storage across snapshots. Each sandbox keeps its own
  changes.
- The snapshot contains the tracked files, executable bits, and symbolic links.
  It contains the committed bytes of Git LFS pointers and other filtered files.
  Submodules and non-UTF-8 repository paths or file names require a directory
  sandbox prepared with `--workspace`.
- `sandbox patch` writes additions, modifications, and deletions as a Git patch.
  It includes the base commit ID when there are changes. Use the same base
  commit when checking and applying the patch. Keep the source repository and its
  base commit available for export.
- The Git repository must be accessible to the engine. The engine needs Git
  on `PATH`; the Podbag VM supplies it on macOS.

Open **Git sandboxes** in Podbag Desktop. On your first visit, a three-step guide covers shared files, branch workspaces, and MCP. Select **Skip** to go straight to the workspace list. Open **Quick guide** to revisit it.

In a newly initialized repository, select **Create first commit and sandbox**. Desktop creates an empty first commit on the current branch and starts its workspace. Working files and staged changes stay in the repository.

Enter a workspace name when creating a sandbox, or use the suggested name. Select a workspace and choose **Rename** to change its name while running or stopped. Existing MCP connections keep using its sandbox ID.

Select a workspace to open its shell or save a patch.
Search by workspace name, repository path, or branch. To create one, choose **New sandbox**,
select a repository with **Browse**, and choose a branch or enter a Git ref. Press **W** in `podbag tui`
on the local engine to create a sandbox from the current repository. Select a branch
to create the sandbox with a suggested name. Use **Options** to set a name or runtime
image. In either interface, open a shell to work in `/workspace` and save a Git patch
to recover the changes. `podbag sandbox branches --json` lists the current and local
branches. `podbag sandbox list --json` lists the sandboxes and their pinned revisions.

[Workspace architecture](images/git-sandboxes/architecture.png) · [10-branch benchmark](images/git-sandboxes/benchmark.png)

### Connect a sandbox over MCP

In Desktop, open **Git sandboxes**, select a workspace, and choose **Copy MCP settings**.
Paste the server entry into your MCP client's `mcpServers` configuration and reload the client.
If your agent can edit its settings file, paste the entry in chat and ask it to register this MCP server. Reload the settings, then ask the agent to run `sandbox_list` to check the connection.
For clients with separate fields, enter the copied `command` and `args` as a stdio server.
The settings pin the selected workspace by its full ID.

To manage branches and create workspaces, choose **New sandbox**, browse to a Git repository,
then choose **Copy repository MCP settings**. This connection covers workspaces in that repository.

In the TUI, **MCP server command** shows the stdio command.
Use `podbag sandbox mcp --check --repo PATH` or `--check --sandbox ID` to validate the target on the engine before starting a client.

For branch creation, register a repository instead. Run the command for your
client from the Git repository on macOS or Linux:

```sh
codex mcp add podbag -- podbag sandbox mcp --repo "$PWD"
```

```sh
claude mcp add --transport stdio podbag -- podbag sandbox mcp --repo "$PWD"
```

On Windows, pass the full Windows repository path. The command uses the local
Podbag engine through stdio. New workspaces use the configured runtime image
(`--image`, default `python:3.13-alpine`) and the CLI's network-off default.

| Connection | Available tools |
| --- | --- |
| `--sandbox NAME_OR_ID` | `sandbox_list`, `sandbox_exec`, `sandbox_patch`, `sandbox_start`, `sandbox_stop`, `sandbox_remove` |
| `--repo PATH` | All six tools for that repository, plus `sandbox_branches` and `sandbox_create` |

For example, ask the agent to create a workspace from `feature/search`, run the
project tests there, and return its Git patch. In a repository connection, pass
the workspace name or ID as `sandbox` on each workspace operation. Pass commands
as an `argv` array, such as `["python", "-m", "unittest"]`. Execution returns the
exit code and up to 64 KiB each of stdout and stderr, with truncation flags.
Patch export requires a Git workspace. For a patch larger than 64 KiB or with
non-UTF-8 text, use `podbag sandbox patch NAME > changes.patch`. Stop a workspace
before removing it.

## How containers run

### Forward container logs

Podbag's Linux engine keeps a rotating local log. Both `podbag logs` and `docker logs`
read that copy. Set `--log-driver` on `run` or `create` to forward new lines as well.
The engine connects to the destination from its own host or VM.

```sh
podbag run --log-driver=syslog --log-opt syslog-address=udp://127.0.0.1:5514 \
  --log-opt syslog-facility=local0 --log-opt syslog-format=rfc5424 \
  --log-opt 'tag={{.Name}}' --name web alpine echo hello

docker run --log-driver=journald --log-opt 'tag={{.Name}}' --name worker alpine echo hello
journalctl SYSLOG_IDENTIFIER=worker
```

- `json-file` is the default driver.
- `syslog` accepts `syslog-address` over UDP, TCP, Unix stream or Unix datagram.
  Use IPv4, bracketed IPv6 or `localhost` for UDP and TCP. The default port is `514`.
  With a Unix socket, use an absolute path. The default socket is `/dev/log`.
  `syslog-facility` accepts names such as `daemon` (the default) and `local0`, or a number
  from `0` to `23`. `syslog-format` accepts `rfc3164`, `rfc5424` and `rfc5424micro`.
- `journald` sends to `/run/systemd/journal/socket`. Use the engine's Linux host or VM
  to read entries with `journalctl`. Entries include the container ID, name, image,
  tag, original timestamp and priority.
- Both drivers accept a literal `tag` or a tag with `{{.ID}}`, `{{.FullID}}`,
  `{{.Name}}`, `{{.ImageName}}`, `{{.ImageID}}` and `{{.ImageFullID}}`.
  The default tag is the short container ID.

The engine preserves the local log if the destination is busy, missing or inaccessible.
It counts lines it could not send and waits a second before attempting the next delivery.
UDP delivery remains best effort after the kernel accepts a datagram. The raw Engine API
inspect response includes `PodbagLogDelivery.Dropped` and `PodbagLogDelivery.LastError`
once a delivery error occurs. You can read the same values from `log-delivery.json`
beside the container's local log. The counter includes dropped lines across restarts.

### No daemon

- podbag has no daemon.
- One small **keeper** process (about 2 MiB) watches the containers in the background:
  - it writes their logs,
  - it answers `stop`, `kill` and `wait` for them.
- The keeper starts with the first container. It stops 10 seconds after the last one.
- With no container, nothing runs.
- A container in the foreground, or one that publishes ports, has a small helper process
  of its own while it runs.

### The keeper

- The keeper is the parent of its containers. If it is killed, they stop too.
  - A container that changed its user (`su`, `gosu`), or that runs under an AppArmor
    profile, does not stop by itself: the kernel no longer ends it with its parent.
    podbag ends it the next time it reads the container's state (`ps`, `start`, the
    kubelet's checks), before it reports the container as exited.
- It serves only the user who started it.
- After an upgrade, new containers get their own helper until the old keeper stops.
- Turn it off with `keeper = false` in `config.toml`, or `PODBAG_KEEPER=0`. Then each
  container gets its own `podbag __shim` process.
- `keeper_linger = 10000` (milliseconds) sets how long an idle keeper stays.

### Isolation

- Each container gets new mount, PID, UTS, IPC and cgroup namespaces.
- Without root, it also gets a user namespace.

### Restart policies

- Use `--restart no|always|unless-stopped|on-failure[:N]`.
- No daemon is needed. When a container stops, a small `podbag __restart` process starts
  it again.
- The wait before a restart is 100 ms, then twice as long each time, up to 1 minute.
  After a run of 10 seconds, it is 100 ms again.
- `stop` and `kill` end the restarts until the next `start`.
- `--rm` does not go with a restart policy.
- Nothing starts containers when the machine starts, so `always` and `unless-stopped`
  work the same.
- `inspect` shows the restarts since the last `start`.

### Health checks

- Use `--health-cmd`, `--health-interval`, `--health-timeout`, `--health-retries`,
  `--health-start-period` and `--health-start-interval`. An image's `HEALTHCHECK` works too.
- No process runs between checks. When a check is due, the keeper (or the container's
  helper) starts `podbag __health`.
- `podbag __health` runs the check, keeps the last five results, and stops.
- A check that runs past its timeout is stopped.
- `ps` and `inspect` show the health: `starting`, `healthy` or `unhealthy`.
- `--no-healthcheck` turns the image's check off.
- Images pulled with an older podbag get their check at the next pull.

## Images

### Storage

- Each distinct file is stored once, whatever image it comes from.
- Identical files in different images share the page cache (memory). In hard-link trees
  (without root) they must have the same time too: see [File times and links](#file-times-and-links).
- The store keeps at most 10 GiB by default.

### How a container sees its image

- **composefs** (as root, Linux 6.5 or later):
  - each image has a small metadata file (EROFS) that lists its files,
  - podbag mounts it once; all containers of the image share that mount,
  - a pull does not unpack a folder tree.
- **Hard-link trees** (without root, or on older kernels):
  - each image is unpacked once, as a folder of hard links to the stored files.
- Both ways show the same files, owners, modes, times, extended attributes and hard links.

### File times and links

- Files keep the times they have in the image:
  - Python's `.pyc` files stay valid, so containers do not compile them again,
  - nginx sends the same `ETag` and `Last-Modified` headers as with Docker.
- In a hard-link tree, files share one inode only when their times match too. A file
  with the contents of another but a different time gets a copy of its own. A rebuilt
  image whose files got new times shares less with the old one.
- Crontabs (`/etc/crontab`, and everything in `/etc/cron.d` and `/var/spool/cron`) get
  an inode of their own: cron skips a crontab that has more than one link.
- Images stored by podbag 0.1.0 keep the times and links they had. To fix them, remove
  them and pull or load them again.

### Damaged files

- podbag writes new files to disk before it records them. A crash cannot leave an image
  whose files never reached the disk.
- A stored file that a crash cut short is written again by the next pull or load that
  reads a layer with that file. All images that share the file get it back.
- `podbag system verify` reads every stored file and checks its hash:
  - it names the images that use a damaged file, and exits with 1,
  - `--fix` removes those images (not the ones a container uses); then pull or load
    them again.

### Choose the method

- As root, podbag tests composefs once per kernel and remembers the result.
- `podbag check` shows the method in use, and why composefs is not available.
- To use hard-link trees as root too: `image_mount = "hardlink"` in `config.toml`, or
  `PODBAG_IMAGE_MOUNT=hardlink`.
- When the method changes, an image gets what it needs the first time a container uses it.
- Removing an image unmounts it.

### Compression

- podbag can compress images that no container uses. It is off by default.
- It compresses each stored file with zstd (fastest level), file by file:
  - files that two images share stay shared,
  - files smaller than 4096 bytes are not compressed: they would not use fewer disk blocks.
- Example: two python images, two Java images and alpine (725 MB in the store) took
  337 MB after compression.
- Turn it on with `podbag system compression idle`. It works on Linux, macOS and Windows:

```sh
podbag system compression                 # show the setting
podbag system compression idle            # turn it on
podbag system compression idle --after 3d # and compress images unused for 3 days
podbag system compression off             # turn it off
podbag system compression --json          # {"mode":"idle","after":604800}
```

- The command saves `image_compression` and `compress_idle_after` in the engine's
  `config.toml`. Other lines of the file stay as they are.
- On macOS and Windows the setting is kept where the engine runs: in the VM
  (`/var/lib/podbag/config/config.toml`) or in podbag's WSL distribution. A
  `config.toml` on the Mac or in Windows has no effect. Use `podbag system compression`
  or Podbag Desktop (**Settings → Engine → Compress idle images**).
- On Linux you can also edit `config.toml` (`image_compression = "idle"`).
- On Linux and macOS, `PODBAG_IMAGE_COMPRESSION=idle` (or `off`) sets it for one
  command. The environment variable wins over the saved setting.
- An image is idle when no container (also a stopped one) uses it, and it was not used
  for `compress_idle_after`:
  - the default is `"7d"`; other forms are `"36h"`, `"90m"`, `"45s"` and `"0"`,
  - change it with `podbag system compression --after AGE`, `compress_idle_after` in
    `config.toml`, or `PODBAG_COMPRESS_IDLE_AFTER`,
  - the image that a command has just pulled is skipped by that command.
- With `idle`, podbag compresses after `pull`, `load`, `build`, `rmi` and `prune`:
  - one command does at most 256 MiB or 2 seconds of work; the next command goes on,
  - files larger than 32 MiB are left as they are: only `podbag system compress`
    compresses them,
  - when the store is over `store_limit`, podbag compresses before it removes images.
- Compress or decompress at once, whatever the setting:

```sh
podbag system compress                # all idle images
podbag system compress myapp:1 nginx  # these images, whatever their age
podbag system decompress myapp:1      # decompress now: the next container starts at once
```

- `system compress` also compresses files larger than 32 MiB. While it compresses such
  a file, container starts and pulls wait until it is done.
- `system compress` never compresses an image that a container uses:
  - with image names, it prints a message for each such image,
  - without names, it leaves such images out without a message.
- A compressed image is decompressed when a container is created from it, or when a
  build reads it:
  - the first start is slower by the time to decompress the files,
  - measured in a VM on a laptop (4 CPUs, python 146 MB, Java 310 MB): the first
    `podbag run` took 1.4 s for the python image and 1.8 s for the Java image; without
    compression, the same start took 30 ms and 55 ms,
  - the next starts are as fast as before.
- Images that are not compressed start as fast as with the feature off (alpine: the
  same time within 1 ms).
- `podbag system df` has a `Compressed` row: the count of compressed files, and
  `<compressed size> (<size before>)`.
- All sizes (`store_limit`, `system df`, freed bytes of a prune) are bytes on disk, so a
  compressed image counts less.
- `save`, `push` and `podbag system verify` work on compressed images. They read the
  files without decompressing them on disk.
- `dev/bench/compress.sh` measures all of this.

### Import and history

```sh
podbag image import -m "Initial filesystem" -c 'CMD ["/bin/sh"]' rootfs.tar.gz local/rootfs:1
podbag image history --no-trunc local/rootfs:1
```

- Import reads a root filesystem tar from a file, standard input (`-`), or an HTTP(S)
  URL. It accepts plain, gzip and zstd tar archives.
- Builds, commits and imports record their history. Pull and load preserve history
  from the image config. For images stored before this change, the history lists
  layer sizes and shows commands when the original config has been pulled or loaded again.

## Registries

### Log in and out

```sh
podbag login                                         # Docker Hub: asks for the user name and password
echo "$TOKEN" | podbag login ghcr.io -u me --password-stdin
podbag logout ghcr.io
```

- podbag checks the login with the registry before it keeps it.
- Logins live where Docker keeps them: `~/.docker/config.json`, or `config.json` in
  `$DOCKER_CONFIG`. `docker login` and `podbag login` share them.
- With `credsStore` or `credHelpers` in that file, a credential helper keeps the password,
  for example in the macOS keychain. The helper is the program `docker-credential-<name>`.
- Without a helper, the file keeps the login in base64. Only you can read the file (mode
  `0600`), but the password is not encrypted.
- When the registry gives a token for the login (an identity token), podbag keeps the
  token, not the password.

### Registry proxies

Open **Settings → Registry proxies** in Podbag Desktop on Linux or macOS with the local
Podbag engine selected. The saved choice applies to new engine registry requests,
including pulls, pushes, search, and registry authentication. The engine reads it from
`registry-proxy.json` in its configuration directory.

- **Use engine environment** is the default. It uses the engine's proxy environment
  variables, including `ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, and `NO_PROXY`.
- **Connect directly** opens registry connections without a proxy.
- **Manual proxy** uses an HTTP or HTTPS proxy URL, such as
  `http://proxy.example.com:3128`. The URL must omit credentials. Enter bypass rules
  separated by commas. Use exact hosts or IP addresses, `.example.com` or
  `*.example.com` for subdomains, and `*` for every host.

On macOS this configures the Linux VM's engine. Opening the form can start a stopped VM.
The proxy address must be reachable from that VM. Inherited mode uses the engine
environment inside the VM. Docker contexts, container applications, and BuildKit use
their own proxy settings.

### Pull and push

```sh
podbag pull ghcr.io/me/private:1                     # uses the login for ghcr.io
podbag tag myapp:1 localhost:5000/myapp:1
podbag push localhost:5000/myapp:1
podbag search --limit 5 nginx
```

- `pull`, `run` and `create` use the registry's login when there is one.
- Without a login, a private image fails with the command that logs in. A wrong password
  fails with "login failed".
- Registries on `localhost`, `127.0.0.1` or `::1` use plain HTTP, as with Docker. All
  others use HTTPS.
- `search` uses Docker Hub's search. `search localhost:5000/name` asks that registry, if it
  has the same search API.

### How a push works

- The store keeps files, not layer archives. For each layer, a push uses the first of these
  that works:
  - nothing: the repository has the layer already,
  - a mount: the registry copies the layer from another of its repositories, for example
    the base image you pulled from it,
  - an upload: podbag writes the layer again from its files, as `save` does, and compresses
    it with gzip.
- A layer written again gets a new digest. The same files always give the same layer, so a
  second push of the same image sends nothing.
- The image keeps its format: OCI when it came as OCI, else Docker's.
- Each layer goes in one request. podbag does not send layers in chunks.

## Builds

### Build an image

```sh
podbag build -t myapp:1 .                          # ./Dockerfile, with . as the context
podbag build -f app.Dockerfile --build-arg VERSION=2 --target app -t myapp .
tar -c . | podbag build -t myapp -                 # the context as a tar on stdin
podbag build -t myapp - < Dockerfile               # only a Dockerfile, no context
```

- No BuildKit and no daemon: podbag reads the Dockerfile and does each step itself.
- Options: `-t` (more than once), `-f`, `--build-arg`, `--target`, `--no-cache`, `--pull`,
  `--label`, `--network`, `-q`.
- Base images from private registries use your `podbag login`. Through the Docker API,
  podbag uses the logins the docker CLI sends, then your own.

### How the steps work

- `RUN` runs in a podbag container on the image so far, with the build arguments, `ENV`,
  `USER`, `WORKDIR` and `SHELL` of the stage.
  - The network is the default bridge; `--network host|none|<name>` changes it.
  - The files it changed become a new layer. Deleted files stay deleted in the image.
- `COPY` and `ADD` put the files in a new layer, owned by root unless `--chown` says
  otherwise. `--chmod` sets the mode.
  - `ADD` unpacks a local tar archive (plain, gzip or zstd) and downloads a URL.
- `WORKDIR` makes the folder when it is missing.
- Steps that change only settings (`ENV`, `CMD`, `LABEL`, `EXPOSE`, …) make no layer.
- The new layers go into the store like pulled ones: each file is kept once.

### Dockerfiles

- All the classic instructions: `FROM` (`AS`), `RUN`, `CMD`, `ENTRYPOINT`, `ENV`, `ARG`,
  `LABEL`, `EXPOSE`, `VOLUME`, `USER`, `WORKDIR`, `COPY`, `ADD`, `ONBUILD`, `STOPSIGNAL`,
  `HEALTHCHECK`, `SHELL`.
- Variables (`$V`, `${V:-default}`, `${V:+set}`), `ARG` before `FROM`, `# escape=`, line
  continuations, JSON and shell forms, `RUN <<EOF` heredocs.
- Several stages: only the stages the target needs are built. `COPY --from` takes a stage
  name, a stage number or an image.
- `.dockerignore` (or `<Dockerfile>.dockerignore`) leaves files out of the context, with
  Docker's patterns (`**`, `!` exceptions).
- `ARG TARGETARCH` and the other platform arguments have this machine's values.

### The cache

- Each step's result is kept. A step is found again by:
  - the image before it,
  - the instruction, after its variables,
  - the build arguments a `RUN` sees,
  - the contents of the files a `COPY` or `ADD` copies.
- A second build prints `Using cache` for the steps it did not do again.
- `--no-cache` does every step again.
- The steps' images have no name: `podbag system prune` (or `docker image prune`) removes
  them, and the cache entries with them. `docker builder prune` forgets the cache.

### commit, export and diff

- `podbag commit CONTAINER [NAME]`: the container's image plus its changes, as a new image.
  - `-c` sets the config with a Dockerfile instruction: `-c 'CMD ["app"]'`.
  - It works on running containers too, without stopping them.
  - It does not pause a running container (Docker pauses by default), so a file that is
    being written at that moment can be cut.
- `podbag export [-o FILE] CONTAINER`: all its files as a tar, without its volumes.
- `podbag diff CONTAINER`: the paths it changed: `A` added, `C` changed, `D` deleted.

### Managed BuildKit

On native Linux, install `buildkitd`, `buildctl`, and `runc` on your `PATH`.
For rootful builds, also install `buildkit-cni-bridge`, `buildkit-cni-firewall`,
`buildkit-cni-host-local`, and `buildkit-cni-loopback` from the same BuildKit release
on your `PATH`. The worker initializes its bridge even for `--network none`.
For rootless builds, also install RootlessKit and pasta. Set up subordinate user
and group IDs for RootlessKit.

Rootful builds and network changes share a lock on the current Linux network
namespace. It works with a read-only `/run` when `PODBAG_RUNTIME_DIR` points to a
writable location. Local users in the same network namespace can also hold the
lock. Podbag reports a conflict if it cannot acquire the lock within 30 seconds.

```sh
podbag build --buildkit -t app .
podbag build --buildkit --secret id=config,src=/path/to/config --ssh default -t app .
podbag build --buildkit --platform linux/amd64,linux/arm64 \
  --output type=oci,dest=app.tar .
podbag build --buildkit --output type=local,dest=build-result \
  --cache-from type=local,src=/path/to/cache \
  --cache-to type=local,dest=/path/to/cache,mode=max .
```

- Each build runs its own BuildKit worker and uses a private Unix socket. Podbag
  stops the worker before importing or publishing the result. The classic builder
  is the default.
- By default Podbag imports the image for the local platform. Use an OCI archive
  or local output for other platforms. Running foreign binaries during the build
  still requires a suitable emulator. Local output uses a new destination directory.
- `RUN --mount=type=cache` keeps data during the build. Import and export layer
  cache with `--cache-from` and `--cache-to` using a local directory or registry.
- Use file or environment secret mounts and an existing Unix SSH agent socket.
  BuildKit sends the secret and SSH requests through its build session. Keep secret
  files outside the context or exclude them with `.dockerignore`.
- The Docker-compatible `POST /build` endpoint uses the classic builder. To use
  BuildKit from Docker Buildx, enable the [Buildx Engine driver](#buildx-engine-driver)
  on the Linux API service.

<a id="not-supported-in-builds"></a>

### Classic builder limits

- BuildKit features: `RUN --mount`, secrets, SSH, `--output`, cache export and import,
  builds for other platforms, `COPY --parents` and `--exclude`, `ADD --checksum`, `ADD` of a
  Git repository, heredocs in `COPY` and `ADD`. podbag stops with a message; build such
  Dockerfiles with `podbag build --buildkit` or [buildx](#buildx).
- `ADD` of bzip2 or xz archives.
- Changes that a `RUN` makes in a `VOLUME` path stay in the image (Docker drops them).

## Checks

### podbag info

`podbag info` shows the engine version, container counts by state, image count,
storage driver, data directory, and system resources. On macOS it reports on the
Linux VM. On Windows it reports on the WSL2 distribution.

Use `podbag info --json` to get the same JSON fields as the Docker-compatible
`GET /info` endpoint. Both forms work without starting the API service.

### podbag check

- Lists what podbag needs on this system, one line each:
  - the kernel and cgroup v2,
  - how images are mounted (as root),
  - the keeper,
  - without root: `newuidmap`/`newgidmap`, subordinate IDs, `pasta`, the systemd user
    session, AppArmor, linger, and the lowest port a user can publish.
- Each problem comes with the command that fixes it.
- As root, it warns when Docker's firewall blocks bridge networks.
- `podbag check --apparmor-profile` prints the AppArmor profile (see [AppArmor](#apparmor)).

### podbag check-image

- `podbag check-image IMAGE` reads every program and library in a pulled image. It does not
  run them.
- It reports what cannot run:
  - programs built for another C library (glibc in a musl image such as Alpine, or the
    reverse),
  - programs built for another CPU,
  - programs that need a library the image does not have (a warning).
- It exits with code 1 when it finds an error, so CI can use it.

### Clear errors

- When a program cannot start for one of these reasons, `run` and `exec` say why, not just
  "no such file". For example:
  - the program needs `/lib/ld-linux-aarch64.so.1` (glibc), and the image does not have it,
  - a script's first line names an interpreter that the image does not have.

## Volumes

| Option | Effect |
|---|---|
| `-v /host/dir:/dir[:ro]`, `-v ./dir:/dir` | a host folder; made if missing, as with `docker run -v` |
| `-v name:/dir[:ro][,nocopy]` | a named volume in `<data>/volumes/<name>/data`, made on first use |
| `-v /dir` | an anonymous volume, removed with the container by `--rm` or `rm -v` |
| `--tmpfs /dir[:size=64m,mode=1777,…]` | a file system in memory (`nosuid,nodev,noexec` unless asked) |

- The first time an empty local directory volume is mounted, it gets the image's files at its target (with
  their owners and modes). `nocopy` turns this off.
- An image's `Volumes` become anonymous volumes.
- `podbag volume rm` refuses a volume that a container still names.
- Mount targets are found inside the container's root. A symbolic link in the image cannot
  send a mount outside it.
- `/proc` and `/sys` cannot hold mounts.

### NFS volumes

On a rootful Linux engine with kernel NFS client support, create an NFS-backed volume
with the local driver. Replace `nfs.example.com` and `/export` with the server name and
export path.

```sh
podbag volume create --opt type=nfs --opt device=nfs.example.com:/export --opt o=vers=4 shared
podbag run --rm -v shared:/data:ro alpine ls /data
```

The Docker CLI can create the same volume with `docker volume create --driver local`
and the same `--opt` arguments. `type=nfs4` and `device=:/export` with `addr=SERVER`
in `o` are also accepted. The engine resolves server names and makes the NFS connection
on its own network. `o=ro` makes the volume read-only for every container. A mount
can also select read-only access with `:ro` or `--mount …,readonly`.

The Podbag mountpoint shown in volume inspection is a local placeholder. The export
appears at the container's mount target and is never seeded with image files. Removing
or pruning the volume deletes only its local record. Stopped containers still keep
their volume references. On a rootless engine, mount the NFS export outside Podbag and
bind the resulting directory if its permissions allow access from the container.

### Unix-socket volume drivers

A rootful Linux engine can use trusted, locally installed Docker v1 volume drivers.
The operator provides a running driver over a Unix socket named `DRIVER.sock` inside
`/etc/podbag/volume-drivers`, or `$PODBAG_CONFIG_DIR/volume-drivers` when set. The
directory must be owned by root and writable only by root. Only register drivers you
trust to choose host directories for containers.

```sh
podbag volume create --driver my-driver --opt pool=dev workspace
podbag run --rm -v workspace:/data alpine ls /data
```

Docker CLI volume creation and structured `--mount` configurations also accept
the configured driver. Podbag calls `Create`, `Mount`, `Unmount`, and `Remove`.
A driver must accept retries after an interrupted request with the same volume name
and mount ID. Podbag leaves a mount record if the driver fails to unmount and retries
before the next start, container removal, or explicit volume removal. The destination
can be read-only, and the driver directory is never populated with image files.

Plugin volumes are skipped during prune. Explicit `volume rm` calls the driver's
`Remove` operation. The driver's own storage policy determines what happens to its
data. Podbag never removes files from its mount path. Install and start the legacy
driver separately. Managed Docker plugins, network plugin endpoints, and anonymous
volumes using an external driver are outside this support.

## Limits and security

### Options

| Option | Effect |
|---|---|
| `-m, --memory 512m` | `memory.max` (and as much swap); at least 6 MiB |
| `--cpus 0.5` | `cpu.max`; at least 0.01 |
| `--pids-limit 100` | `pids.max`; 0 or less means no limit |
| `--cap-add NAME`, `--cap-drop NAME` | change Docker's 14 default capabilities (`ALL` works; drops first) |
| `--security-opt no-new-privileges` | setuid programs cannot gain privileges (off by default, as in Docker) |
| `--security-opt seccomp=unconfined` | turn off the default seccomp filter |
| `--read-only` | make the root filesystem read-only; volumes and tmpfs keep their own access |
| `--device HOST[:TARGET][:rwm]` | map a host block or character device when the Linux engine runs as root |
| `--device-cgroup-rule 'TYPE MAJOR:MINOR rwm'` | allow devices by type and number when the Linux engine runs as root |
| `--gpus all\|COUNT\|device=ID` | map Linux DRM render devices when the engine runs as root |
| `--gpus 'driver=nvidia,SELECTION'` | map selected NVIDIA devices and driver files |
| `--privileged` | every capability, no seccomp filter, kernel files shown, writable `/sys` and cgroup, any device; host devices are not added to `/dev` |

The target of `--device` defaults to the host path. The access defaults to `rwm`: read,
write, and make device nodes. Without `--privileged`, device access is enforced by the
cgroup. In a VM, the source path names a device in the Linux guest.

`--device-cgroup-rule` allows devices that have no node yet, for example a USB device
that is connected later. `TYPE` is `c` (character), `b` (block) or `a` (both). `MAJOR`
and `MINOR` are numbers, or `*` for any number: `--device-cgroup-rule 'c 189:* rmw'`
allows every USB device. The rule adds no node to `/dev`; the container makes the node
with `mknod`, or receives it in a mount. Without root, podbag refuses the rule, because
the kernel gives a rootless container no device nodes.

With no driver specified, `--gpus` selects Linux `/dev/dri/renderD*` nodes by count,
zero-based index, or node name. The image supplies its userspace graphics libraries.

On a native Linux host with an NVIDIA GPU, install the NVIDIA driver and
[NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/install-guide.html)
1.19.1 or later. Use a current release to get current driver support and security fixes.
Use `--gpus 'driver=nvidia,all'`, `--gpus 'driver=nvidia,2'`, or
`--gpus 'driver=nvidia,device=GPU-UUID'` with the Podbag CLI or the Docker CLI
connected to Podbag. Podbag maps the selected devices and mounts the host driver files
read-only. The toolkit sets up CUDA library links before the container starts. The
image still supplies the application and CUDA runtime it needs.

### Memory budget

- All containers run in one parent cgroup. Its `memory.max` is the budget.
- The default budget is 50% of the host's memory.
- Change it with `memory_budget` in `config.toml` (`"8GiB"`, `"25%"`, or `"0"` for no
  budget), or with `PODBAG_MEMORY_BUDGET`.
- Above 90% of the budget, the kernel frees cache first.
- Above the budget, the kernel stops one container.
- `ps` and `inspect` show why: `Exited (137, out of memory: memory budget)` or
  `… container limit`.
- Rarely, the kernel stops a second container before the first one's memory is free.

### Where the cgroups are

- As root: `/sys/fs/cgroup/podbag/<id>`.
- Without root:
  - the keeper runs in one systemd scope in the user's `podbag.slice`
    (`systemd-run --user --scope`),
  - each container's cgroup is below it, `<scope>/c/<id>`, so a start needs no
    `systemd-run` of its own,
  - without the keeper, each container gets its own scope, `podbag-<id>.scope`.
- `exec` runs commands in the same cgroup.

### Security defaults

- Docker's 14 default capabilities.
- A seccomp filter that refuses dangerous system calls: loading kernel modules, kexec,
  mount, new namespaces, keyrings, BPF, and others.
- Hidden kernel files: `/proc/kcore`, `/proc/keys`, `/sys/firmware`, and others.
- Read-only kernel settings: `/proc/sys`, `/proc/sysrq-trigger`, and others.
- Devices:
  - a container can make device nodes, as with Docker,
  - it can open only the usual ones: `/dev/null`, `zero`, `full`, `random`, `urandom`,
    `tty`, `ptmx`, terminals and `net/tun`,
  - as root, a cgroup BPF program applies runc's rules; without root, the user namespace
    refuses device nodes.
- `exec` gets the same rules.

### --privileged

- Turns all of these defaults off.
- Without root, it gives nothing the user does not have already:
  - the capabilities hold only inside the container's user namespace,
  - the host's kernel settings stay out of reach,
  - no host device is passed in.
- As root, the container has the host's root powers.

## Watch and change containers

### stats

- `podbag stats [--no-stream] [-a] [CONTAINER...]` prints the table of `docker stats`.
  Without `--no-stream`, it draws it again every second.
- The numbers come from the container's cgroup:
  - CPU: `cpu.stat`, against the host's CPU time,
  - memory: `memory.current` without the inactive file cache, against the lowest limit:
    its own, the memory budget, or the host's memory,
  - block I/O: `io.stat`; processes: `pids.current`.
- Network use comes from the container's network namespace (`/proc/<pid>/net/dev`).
- A container without a cgroup (rootless without a systemd user session) shows its
  processes and network only. podbag says why.

### top

- `podbag top CONTAINER` lists the container's processes with the columns of `ps -ef`.
- The processes come from the container's cgroup, or from its PID namespace.
- `podbag top CONTAINER -o pid,comm`: other options go to the host's `ps`, as separate
  arguments. Only the container's rows stay. The output needs a PID column.

### pause and unpause

- `podbag pause` freezes every process of the container with the cgroup freezer
  (`cgroup.freeze`). `unpause` lets them run again.
- `ps` shows `Up … (Paused)`.
- `exec` and `start` are refused while it is paused.
- `stop`, `kill` and `rm -f` still work: podbag sends the signal, then thaws the container,
  so its processes can handle the signal (as Docker does).
- Pausing needs a cgroup.

### rename

- `podbag rename OLD NEW` works while the container runs, too.
- The other containers on its networks find it by the new name at once: podbag rewrites
  their `/etc/hosts`.
- A name in use is refused.

### update

- `podbag update [OPTIONS] CONTAINER...` changes limits and the restart policy:
  `-m`, `--memory-swap`, `--memory-reservation`, `--cpus`, `--cpu-quota`,
  `--cpu-period`, `-c/--cpu-shares`, `--cpuset-cpus`, `--cpuset-mems`, `--pids-limit`,
  `--blkio-weight`, `--restart`.
- A running container gets the new values in its cgroup at once. Later starts keep them.
- CPU shares become `cpu.weight`, and the block I/O weight becomes `io.weight`, as runc
  converts them.
- Values are checked like Docker checks them.
- A container without a cgroup can change its restart policy only.

## Networks

### Options

| Option | Effect |
|---|---|
| `--network bridge` (default) | the default network: bridge `podbag0`, `10.77.0.0/16` (`default_subnet` in `config.toml`) |
| `--network NAME` | a network from `podbag network create`; its containers find each other by name |
| `--network A --network B` | more bridge networks (`eth1`, …); the default route stays on the first |
| `--network-alias NAME` | one more name on the first user network |
| `--network host` | the host's network |
| `--network none` | loopback only |
| `--ip ADDRESS`, `--ip6 ADDRESS` | request a fixed address on the first bridge network |
| `-p [IP:][HOST:]CONTAINER[/tcp\|udp]` | publish a port; without a host port, the kernel picks one (see `ps`, `inspect`) |
| `--add-host NAME:IP` | one more line in `/etc/hosts`; `NAME=IP` and IPv6 (`NAME=[::1]`) work too |
| `--add-host NAME:host-gateway` | `NAME` leads to the host (see [host-gateway](#host-gateway)) |
| `--dns IP` | a DNS server; given ones replace the default servers |
| `--dns-search DOMAIN` | a search domain; given ones replace the host's; `.` means none |
| `--dns-option OPT` | a resolver option, like `ndots:2`; given ones replace the host's |

### Names and addresses

- New networks get `10.78.<n>.0/24`, unless `--subnet` gives another.
- `podbag network create --ipv6 NAME` adds a local IPv6 subnet to the IPv4 bridge.
  Specify a subnet with `--subnet6`, or use the default ULA `/64`. For Docker CLI use
  `docker network create --ipv6 --subnet fd42:1234::/64 NAME`.
- IPv6 addresses reach peers on the same bridge. External routing and published ports
  continue to use IPv4.
- Fixed addresses must be inside their subnet and outside its reserved addresses. The
  engine refuses an address already assigned to another running container.
- A subnet that overlaps another network or a host route is refused.
- Container names and aliases are written into each container's `/etc/hosts`. podbag
  updates them when containers start, stop or change their network attachments.
- By default, when two containers share an alias, the first one found in `/etc/hosts`
  answers. Enable embedded DNS to receive the addresses of every matching peer.
- `podbag network connect [--alias NAME] [--ip ADDRESS] [--ip6 ADDRESS] NET CONTAINER` and
  `podbag network disconnect NET CONTAINER` change the container's secondary bridge
  networks. The change takes effect immediately while the container runs and also
  applies to later starts. The primary bridge and its default route stay in place.
  Containers using host, none or a shared network namespace cannot join another bridge.

### Desktop network settings

Open **Settings → Network** with the local podbag engine selected. Set the default
IPv4 subnet and choose IPv4-only or IPv4 and IPv6. Dual stack requires a free IPv6
subnet. The Desktop shows both the saved defaults and any initialized bridge subnets.
Subnet defaults apply when the default bridge is first created. Saving never
readdresses an initialized bridge or any other existing network. IPv6 addresses
reach peers on the bridge. External routing and published ports use IPv4.

Enable embedded DNS or filter direct IPv4 (A) or IPv6 (AAAA) queries. The resolver
returns an empty successful answer for the filtered query type and omits that
address family from local ANY responses. DNS settings apply the next time an
eligible bridge container starts. Running containers retain their resolver settings.
Explicit DNS servers and a custom `/etc/resolv.conf` bypass the embedded resolver.

The matching settings in `config.toml` are `default_subnet`, `default_ipv6_subnet`
(an empty string selects IPv4-only), `embedded_dns` and `dns_filter`
(`none`, `ipv4` or `ipv6`). The corresponding `PODBAG_DEFAULT_SUBNET`,
`PODBAG_DEFAULT_IPV6_SUBNET`, `PODBAG_EMBEDDED_DNS` and `PODBAG_DNS_FILTER`
environment variables take precedence.

### Extra hosts and DNS

- `--add-host` lines come after `localhost` and before the container's own line, as in
  Docker. They stay when podbag rewrites `/etc/hosts`.
- Without `--dns`, a bridge container gets the host's servers as root, and pasta's
  forwarder (`169.254.1.1`) without root. `--dns` replaces them in both modes.
- With `--network host` or `none`, the container gets the host's `/etc/resolv.conf`.
  Each `--dns` option replaces its part of that file.
- The Docker API takes `ExtraHosts`, `Dns`, `DnsSearch` and `DnsOptions`, and `inspect`
  shows them.

### Embedded DNS

Set `embedded_dns = true` in `config.toml` or run with `PODBAG_EMBEDDED_DNS=1`. This
applies to bridge containers when they start. Each enabled container gets a private
resolver at `127.0.0.11` on port 53 over UDP and TCP. It returns IPv4 and IPv6 addresses
for names and aliases on its attached user bridges. Live attachment changes take effect
in subsequent DNS queries. The default bridge does not publish container names.

Other names are sent to the usual upstream servers. In rootless mode that is pasta's
forwarder. An explicit `--dns` server list or a mount over `/etc/resolv.conf` takes
priority and bypasses the embedded resolver. DNS search domains and resolver options
still apply. Each enabled container keeps its shim process to serve these requests.

### host-gateway

`--add-host NAME:host-gateway` writes the host's address, found at each start:

| Where | Address |
|---|---|
| Linux, as root, bridge network | the network's gateway (the host's side of the bridge) |
| Linux, `--network host` | `127.0.0.1` |
| macOS VM | the Mac's address on the VM network; it reaches Mac services that listen on all addresses, not on `127.0.0.1` only |
| Linux without root, bridge network | refused: pasta keeps the host's addresses away from containers |
| `--network none` | refused: no network |
| Windows (WSL) | refused: podbag cannot tell the Windows host's address |

- Where it is refused, the CLI stops with an error. Give the host's address instead:
  `--add-host NAME:IP`.
- The Docker API (and so Compose) makes the container without that one entry, and says so
  in a warning. The other entries and DNS settings still apply.

### How it works

- As root:
  - the bridges are in the host's network namespace,
  - the NAT rules are in an nftables table named `podbag`; no other table is changed,
  - IPv4 forwarding is turned on.
- Without root:
  - one session process per user holds a user namespace and a network namespace, with the
    bridges in it,
  - `pasta` connects them to the host; DNS goes through pasta at `169.254.1.1`,
  - the first container starts the session, and the last one stops it.
- Published ports go through each container's helper, in both modes. The container sees
  the gateway as the client's address.

## Docker API

### Start it

- `podbag system service` serves the Docker Engine API on a Unix socket: version 1.47,
  and clients down to 1.24.
- It is not a daemon: containers do not depend on it.
- The default Linux service sleeps after 60 seconds without engine work. Running
  containers and active commands keep it awake. The next Podbag command wakes it.
- Set `PODBAG_ENGINE_IDLE` in seconds before starting the default Linux service (`0`
  disables sleep). An explicit `--timeout` measures time without open connections.

```sh
podbag system service &         # without root
podbag system docker use        # the docker command now goes to podbag
docker run --rm -it alpine sh
podbag system docker restore    # back to the context you had (Docker Desktop, …)
```

- `podbag system docker status` shows where the `docker` command goes: podbag, Docker
  Desktop, OrbStack, Colima, or another host.
- `use` makes a docker context named `podbag` when there is none, remembers the context in
  use, and makes `podbag` the current one. `restore` goes back. Other contexts are never
  changed or removed. It needs the docker CLI.
- `DOCKER_HOST` wins over contexts. In a shell that sets it, `status` says so.
- The same switch is in the TUI (`D`) and the desktop app.
- By hand, it is: `docker context create podbag --docker
  host=unix://$XDG_RUNTIME_DIR/podbag/docker.sock` (as root: `/run/podbag/docker.sock`),
  then `docker context use podbag`. Or set
  `DOCKER_HOST=unix://$XDG_RUNTIME_DIR/podbag/docker.sock` in one shell.
- On Windows, the docker CLI cannot reach podbag's API yet.

- With systemd, the service can start on the first connection:
  - `podbag system service --print-units` prints a socket unit and a service unit,
  - put them in `~/.config/systemd/user/` (as root: `/etc/systemd/system/`), and enable
    the socket unit.
- The socket is private to its user (`0600`; `0660` as root).

### What works

- System: `version`, `info`, `system df`, `events` (live only; there is no history).
- Images: `pull`, `push`, `images`, `image inspect`, `tag`, `rmi`, `image prune`, `save`,
  `load`, `import`, `history`, `search`, `build` with the classic builder (see
  [Builds with the docker CLI](#builds-with-the-docker-cli)), `builder prune`.
- Registries: `login` (the docker CLI keeps the login; podbag checks it), and private
  pulls, pushes and build base images with the login the docker CLI sends.
- Containers: `run` (attached, `-d`, `-i`, `-t`, `--rm`), `create`, `start [-a]`, `stop`,
  `restart`, `kill`, `wait`, `rm`, `logs` (`-f`, `--tail`, `-t`, `--since`), `attach`,
  `ps` (filters `label`, `name`, `id`, `status`), `inspect`, `port`,
  `exec` (`-i`, `-t`, `-d`, `-e`, `-w`, `-u`), `cp`, `commit`, `export`, `diff`,
  `container prune`, `stats`, `top`, `pause`, `unpause`, `rename`, `update`.
- Volumes and networks: `create`, `ls`, `inspect`, `rm`, `prune`.

### What does not work

- Refused: GPU drivers other than Linux DRM or NVIDIA, `--pid host`,
  `--volumes-from`, `--link`, port ranges, and other network or volume drivers.
- Accepted with a warning, because ignoring them is safe: ulimits, unsupported log drivers, fixed
  addresses.
- Unsupported build options and plugins return 501. To use BuildKit, start the
  service with `--buildkit` or use a `docker-container` builder.
- Swarm mode supports Docker Engine and Podbag managers and workers. See [Swarm mode](#swarm-mode).

### cp, save and load

- `docker cp` works on running and stopped containers:
  - in a running container, it goes through the container's own mounts,
  - in a stopped container, podbag mounts its files privately for the copy, and no start
    begins meanwhile,
  - paths are the container's: a link to `/etc` means the container's `/etc`,
  - `/proc` and `/sys` come out empty, as with Docker,
  - a copy into a `--read-only` container is refused, running or not, unless it goes
    into a writable volume or bind mount (`container rootfs is marked read-only`),
  - a copy into a read-only mount is refused (`mounted volume is marked read-only`).
- `docker save` writes Docker's archive format:
  - the store keeps files, not layer archives, so the saved layers (and the image ID) get
    new digests,
  - it keeps the image's command, environment, user, working folder, volumes, health
    check, labels, exposed ports, stop signal and recorded history.
- `docker load` reads `docker save` archives and OCI image layouts, plain or gzip:
  - it checks every digest,
  - it refuses an archive that is larger than the store limit.

### Differences from Docker

- `docker attach` to a container that another process started reads its output from the
  log. It cannot send input.
- When a client leaves an attached `exec`, the command ends. (Docker keeps it running.)
- Volumes and networks keep their labels.

### Docker Compose

On Linux and macOS, Podbag can build and run Compose projects on its own.
If `docker compose version` succeeds, `podbag compose` keeps using that plugin.
Otherwise it uses the built-in commands. Both use Podbag's socket and leave the
current Docker context unchanged.

To use the built-in commands even with Docker installed, run:

```sh
export PODBAG_COMPOSE_PROVIDER=native
podbag compose version
podbag compose config --services
podbag compose up -d
podbag compose ps
podbag compose logs
podbag compose down
```

The built-in commands start Podbag's service on Linux or its VM on macOS as needed.
`version` and `config` work offline. Keep the same provider throughout a project's
lifetime. Each provider manages its own resources.

To build a service from a local Dockerfile and apply a development override:

```sh
podbag compose -f compose.yaml -f dev.yaml config
podbag compose -f compose.yaml -f dev.yaml build web
podbag compose -f compose.yaml -f dev.yaml up -d
```

- Repeat `-f FILE` in merge order, or use a colon-separated `COMPOSE_FILE`.
  Without either, Podbag searches the current directory and its parents for
  `compose.yaml`, `compose.yml`, `docker-compose.yaml` or `docker-compose.yml` and
  loads a matching `.override.yaml` or `.override.yml` when present. Relative bind
  paths, local build contexts and service `env_file` paths start at the first
  file's directory.
- Podbag expands variables in each file's values before merging. The shell takes
  precedence over the first file's `.env`. Repeat `--env-file PATH` to load specific
  files instead. Later files win. Use single-line `NAME=VALUE` assignments.
  Single quotes preserve literal values. Use `$VAR`, `${VAR}`, `${VAR:-default}`,
  `${VAR:?message}`, `${VAR:+alternative}` or `$$` for a literal dollar sign.
  Omit the colon to distinguish an empty value from an unset variable.
  `config` prints expanded values, including values from service environment
  files. Use `config -q` to validate without printing secrets.
- Set `env_file: app.env` on a service to pass variables to its containers.
  A list loads files in order, including entries appended by override files.
  Later entries win and `environment` takes precedence even for empty values.
  Use `{path: dev.env, required: false}` to skip a missing file or
  `{path: literal.env, format: raw}` to keep quotes and dollar signs as written.
  Each service has its own environment. These files do not supply variables
  for expanding the Compose YAML.
- Services without `profiles` start by default. For `profiles: [dev, debug]`,
  enable either profile with `podbag compose --profile dev up -d`.
  Repeat `--profile`, use `--profile '*'` for all profiles or set a comma-separated
  `COMPOSE_PROFILES` when no flag is given. List names with `config --profiles`.
  Starting a service by name enables its profiles and starts just that service
  and its dependencies. Enable any other profiles its dependencies require.
  Use the same profile flags with `down`.
- Later files override individual environment variables, build arguments and
  mounts at the same container path. Commands, entrypoints and health check
  tests replace earlier ones. Set the project name with `-p NAME`,
  `COMPOSE_PROJECT_NAME` or top-level `name`. The default is the directory name.
- `build [SERVICE...]` uses `podbag build` and accepts `--no-cache` and `--pull`.
  Use `build: ./app` or a mapping with `context`, `dockerfile` (relative to the
  context), `args`, `target`, `network`, `no_cache` and `pull`. Without `image`,
  Podbag tags the result as `PROJECT-SERVICE`. On macOS, share the local build
  directory with the VM.
- A remote `build.context` can point to an HTTP(S) tar archive (plain, gzip or
  zstd, up to 1 GiB) or a text Dockerfile (up to 4 MiB). The latter has an empty
  context. For a Git repository, install Git and use a URL such as
  `https://example.org/app.git#main:backend`. The part after `#` selects a
  branch, tag or commit and an optional subdirectory. Omit it to build from
  the default branch. Use `git+https://` for repositories without a `.git`
  suffix. For an archive or Git tree, keep `dockerfile` inside the selected
  context. Only a build fetches remote data.
- Git contexts include nested submodules at the commits recorded by their
  parent repositories. A subdirectory can point inside a submodule. Podbag
  skips unrelated submodules and excludes Git metadata directories and files
  named `.git`. Use HTTP(S), SSH, Git or relative submodule URLs. A local
  file URL or an unavailable commit stops the build before the builder runs.
- `up -d [SERVICE...]` builds missing images, pulls other missing images and starts one
  container per service in dependency order. `up -d --build` rebuilds first.
  A changed image ID replaces the built service's container. Keep persistent
  data in volumes. Run `down` before changing other container settings.
  `down` removes project containers and networks. Add `-v` to remove named volumes.
- `exec SERVICE COMMAND` runs in a service container. `run --rm SERVICE COMMAND`
  starts its dependencies and runs a temporary container without publishing ports.
- Services support `image`, `command`, `entrypoint`, `container_name`, `hostname`,
  `user`, `working_dir`, `read_only`, `environment`, short-form `ports`, bind mounts
  and named volumes, `tmpfs` lists, network lists, `restart`, `stop_grace_period`,
  health checks and `depends_on` with `service_started` or `service_healthy`.
  A health wait lasts up to two minutes. Declare networks and volumes with empty
  settings.
- Use `PODBAG_COMPOSE_PROVIDER=docker` for attached `up`. This requires the Docker
  CLI with its Compose plugin. Start
  `podbag system service --timeout 0` or enable socket activation on Linux.
  On macOS, run `podbag vm start` if neither the VM nor its standby is running.
  Use `podbag compose --help` to see the selected provider's options.
- By default, names live in each container's `/etc/hosts`. When replicas share a name,
  the first one answers. The optional embedded DNS resolver returns every matching
  address for direct DNS queries.
- With the plugin, `podbag compose build` works with the classic builder (see below)
  or a buildx builder (`--builder`).
- Compose's `stop_grace_period` is saved in `Config.StopTimeout`. Stop and restart
  use it unless the caller supplies a timeout. With neither setting, podbag waits
  10 seconds. A zero timeout allows immediate killing; a negative timeout waits
  for exit without a deadline.

### Builds with the docker CLI

```sh
export DOCKER_BUILDKIT=0          # the classic builder: podbag builds the image
docker build -t myapp .
docker compose build
```

- podbag serves the classic builder (`POST /build`), and its `_ping` answers
  `Builder-Version: 1`.
- A docker CLI with the buildx plugin still sends `docker build` to buildx, whatever the
  server says. `DOCKER_BUILDKIT=0` makes it use the classic builder.
- Use the [Buildx Engine driver](#buildx-engine-driver) or select the `docker-container`
  driver for `docker buildx build`.
- The build works as `podbag build` does: see [Builds](#builds).

### BuildKit over the build API

On Linux, start `podbag system service --buildkit` to accept `POST /build?version=2`.
Send a local context as a tar archive, optionally compressed with gzip or zstd.
The service loads the image for the host's platform and returns its image ID in
the JSON response. The classic builder remains the default.

```sh
tar -czf context.tar.gz Dockerfile src
curl --unix-socket "$XDG_RUNTIME_DIR/podbag/docker.sock" \
  --header 'Content-Type: application/x-tar' --data-binary @context.tar.gz \
  'http://localhost/build?version=2&t=myapp'
```

The endpoint supports tags, build arguments, labels, a target stage, the
`X-Registry-Config` header and the `pull`, `nocache` and `q` options. It has
no remote context, client session, external cancellation, cache import, or custom exporter.
Use [Buildx](#buildx) for those build workflows.

### buildx

- buildx's `docker-container` driver runs BuildKit in a podbag container (privileged), and
  loads the result through `docker load`.

```sh
docker buildx create --driver docker-container --name podbag --use
docker buildx build --load -t myapp .      # then: docker run myapp
docker compose build --builder podbag
```

- The builder keeps running after the service stops: it is an ordinary container.
- Its cache stays in its volume until `docker buildx rm`.
### Buildx Engine driver

On Linux, start the Unix socket service with `--buildkit`. Install the
[Managed BuildKit prerequisites](#managed-buildkit) on the service's `PATH`.
Use another terminal for the Docker commands.

```sh
podbag system service --buildkit --socket "$XDG_RUNTIME_DIR/podbag-buildkit.sock"
```

```sh
export DOCKER_HOST=unix://$XDG_RUNTIME_DIR/podbag-buildkit.sock
docker buildx inspect default
docker buildx build --builder default --secret id=config,src=/path/to/config \
  --output type=local,dest=build-result .
docker buildx build --builder default -t myapp .
docker image inspect myapp
docker buildx build --builder default --load -t myapp:loaded .
docker buildx build --builder default -t myapp --output type=docker,dest=myapp.tar .
```

- Buildx sends its build context, secret mounts and SSH mounts through the session.
  The worker starts on the first Buildx request and uses a private Unix socket.
  Podbag removes it after 15 seconds without a Buildx connection or when the service
  stops. Use an explicit cache exporter to retain cache between workers.
- The default output and `--load` install one platform's image in Podbag. All supplied
  tags become available to `docker image inspect` and `podbag run` after a successful build.
  Use `--output type=docker,dest=...` to save an archive. Run `podbag push IMAGE` after
  building to publish a loaded image. Use a `docker-container` builder for multi-platform
  output.
- Use `DOCKER_BUILDKIT=0` to select the classic `POST /build` path.

## TUI and GUI

- `podbag tui` shows containers, images, volumes and networks in the terminal.
- `podbag-desktop` shows them in a window, with a tray (menu bar) item.
- Both are clients of the Docker API. They work the same on Linux, macOS and Windows.

### Terraform projects

Run these commands from a Terraform project, or set the directory with `--project`.

```sh
podbag terraform init --aws-version 5.0.0
podbag terraform validate
podbag terraform plan
```

- In `podbag tui --engine podbag`, press **T** or choose **Actions → Terraform**.
- Enter the project directory and AWS provider version, then select a command.
- The CLI, TUI and Desktop use the same local mirror. After `init`, two bars compare the project file total with the mirror's allocated disk space.
- Use `--aws-version ''` on each command, or clear the version in the TUI, to use the project's normal provider installation.

### Which engine they use

- Choose Podbag, Docker, Podman, Kiri, a named Docker context or a Docker API socket.
- The order:
  1. `podbag tui --engine podbag|docker|podman|kiri|context:NAME|unix:///path`, for one run.
  2. The saved choice. Both UIs read and write it in `ui.json`: `~/.podbag/ui.json` on
     macOS, `~/.config/podbag/ui.json` on Linux, `%LOCALAPPDATA%\podbag\ui.json` on
     Windows.
  3. `DOCKER_HOST`, when it is a Unix socket (`unix://…`).
  4. podbag's own socket.
- Docker is found as the docker CLI finds it: `DOCKER_HOST`, the current context, then the
  usual sockets.
- Docker is never started. When it does not answer, the UIs say how to start it.
- The Podman preset uses its default machine on macOS and Windows. On Linux, enable
  the rootless Podman API with `systemctl --user start podman.socket`. Root uses
  `/run/podman/podman.sock`. The Kiri preset uses Kiri's standard socket or Windows pipe.
- For OrbStack, Colima and other Docker API engines, select their Docker context.
  Use a custom Unix socket for an alternate machine or socket path. SSH, TLS and Windows
  pipe connections use the host Docker CLI. On Windows, a Unix socket selects the TUI inside WSL.

```sh
podbag tui --engine podman
podbag tui --engine context:orbstack
podbag tui --engine unix:///run/kiri/docker.sock
```

- podbag's own socket:
  - Linux: `$XDG_RUNTIME_DIR/podbag/docker.sock` (as root: `/run/podbag/docker.sock`).
    A command starts the API service on demand. Desktop and TUI background refreshes
    let the service sleep while it is idle.
  - macOS: `~/.podbag/run/docker.sock`. The TUI starts the VM when it is off. The desktop
    app asks first, with a Start VM button.
  - Windows: the TUI and Desktop use `podbag.exe system dial-stdio` to reach the WSL engine.
    Both can use the Windows kubeconfig, registry credentials and VM controls.
    To point the Docker CLI at Podbag’s Unix socket, run that Docker CLI inside WSL.

### Migrate between engines or Kubernetes clusters

#### Start a migration

- TUI: press `a` and choose **Migrate**.
- Podbag Desktop: expand **Migrate** in the sidebar. The list shows the resources on your
  local engines.
- Select **Engine** or **Kubernetes**. Choose a resource type to filter the list.
- For Kubernetes, choose a source cluster and namespace.
- Select a resource, choose its destination and start.
- The dialog shows the progress and verifies the destination. The source stays.
- A destination container or volume with the same name blocks the copy. An identical
  image is used again.

#### What is copied

- **Images**: a single-platform image archive, with the selected tag and its layers.
- **Containers**: stop them first.
  - Podbag saves the writable filesystem and copies the named and anonymous volumes.
  - It creates a stopped container with the same name, command, environment and
    supported runtime settings.
  - Create custom networks on the destination first.
  - Host bind mounts need a separate file transfer.
  - To use the destination engine's logging driver and process limits, select this
    option in the review, or pass `--destination-defaults` to the CLI. Podman containers
    with journald and per-container ulimits can then be copied to Podbag.
  - Other unsupported runtime settings stop the transfer.
- **Volumes**: files from local Docker-compatible volumes, with hidden files, links,
  permissions and ownership.
  - Stop the workloads that write to the source volume first.
  - Podbag uses a BusyBox 1.36.1 helper image and temporary local disk space.
- **Kubernetes**: standalone Pods, Services, Deployments and filesystem PVCs.
  - Select two kubeconfig contexts and an existing destination namespace.
  - Kubernetes gives new UIDs, service addresses and node ports.
  - Migrate PVCs before the workloads that use them.
  - OpenShift Routes are not copied. A Route's host belongs to its cluster.
  - The destination needs the referenced images, credentials and configuration.
  - A bound claim needs compatible storage and permission to create temporary Pods and
    use `pods/exec` in both namespaces. Podbag copies the files through those Pods and
    checks them on the destination.
  - Stop the writers before you start.
  - Raw block devices and CSI snapshots need a storage-specific transfer.
  - When a bound claim fails during the copy, the destination claim keeps its storage
    and has the annotation `podbag.io/migration-state=copying`.

#### From the CLI

- The CLI does the same engine transfers. Docker and Podbag must run:

```sh
podbag migrate --from docker --to podbag image example/app:1
podbag migrate --from podman --to podbag volume app-data
podbag migrate --from context:staging --to podbag container web
```

### Dashboard operations from the CLI

- These commands need no terminal UI.
- List, inspect and settings commands print JSON.
- Migration progress and errors go to standard error.

| Command | Operation |
|---|---|
| `podbag engine choices`, `podbag engine local` | List engine presets, Docker contexts and local migration sources |
| `podbag engine use context:staging`, `podbag engine status` | Save the selected engine for both dashboards and show its API version |
| `podbag engine --target docker list container` | List containers on a specific engine without changing the saved choice |
| `podbag engine inspect image example/app:1` | Read the resource's details from the selected engine |
| `podbag engine --target docker exec -it web sh` | Run a shell in a container |
| `podbag engine action restart web`, `podbag engine logs web --follow` | Control a container or read its logs |
| `podbag engine events` | Stream changes to the selected engine in JSON lines |
| `podbag engine create-volume app-data`, `podbag engine prune volume --force` | Create a volume or remove unused volumes |
| `podbag import list`, `podbag import images example/app:1 example/app:2` | List available tags and copy selected images from Docker to Podbag |
| `podbag settings language ko`, `podbag settings theme dark` | Change the TUI language and theme. Omit the value to read the setting |
| `podbag settings sidebar --visible true --width 24` | Show and resize the TUI sidebar |
| `podbag settings startup enable` | Start Podbag Desktop at login. Use `status` or `disable` to inspect or turn it off |
| `podbag settings registry list`, `podbag settings registry host custom registry.example.com` | List registry presets and accounts or configure a preset's host |

#### Engine selection

- The engine commands use the same saved engine as the dashboards.
- `--target` selects another engine for one command. `--from` and `--to` change the
  import endpoints.
- `podbag engine --help` lists the other commands: remove, rename, pull, search, stats
  and processes.
- Windows: a custom Unix socket is a socket inside Podbag's WSL distribution. For
  `engine exec` on it, install the Docker CLI in that distribution.

#### Registry presets

- Log in with `podbag login <host>`.
- `podbag settings registry show <preset>` shows the preset's account and any cloud
  login command.
- After you save a configurable host, `podbag engine pull team/app:1 --registry custom`
  uses it.

#### Kubernetes commands

Manage the same local cluster from the CLI, the TUI or Desktop. On macOS, creation
uses the Podbag VM by default. Use `--engine current` to select the local engine from
your Docker configuration. Linux and Windows use that engine by default. Desktop
packages supply Kind beside the executable. A standalone CLI needs `kind` on its PATH.
See [Local development cluster](#local-development-cluster) for prerequisites.

```sh
podbag kube status                      # JSON object, or null if no local cluster exists
podbag kube create --nodes 2            # One control plane and one worker
podbag kube create --runtime podbag     # Experimental: podbag runs the pods
podbag kube create --help               # Engine, runtime and Kubernetes version options
```

`podbag kube reset` recreates the managed cluster with its saved settings.
`podbag kube delete` removes it. Both commands erase its workloads and data.
Pass `--context <managed-context>` to either command to require the exact context
reported by `status`. In `podbag tui`, press **F6** and choose **Install local Kubernetes**
or **Manage local cluster**. The TUI asks for confirmation before resetting or removing it.
Choose **Kubernetes resources** to browse any configured cluster.

- Install `kubectl` on the host.
- `--context` selects a kubeconfig context.
- The context's default namespace applies. `--namespace` selects another one. `-A`
  lists all namespaces.
- Resource types: `pod`, `service`, `deployment` and `claim` (alias `pvc`).
- On OpenShift, `route` also works. A Route is the public address of a Service.
- A context is OpenShift when its API serves `route.openshift.io/v1`. Only then does
  `counts` include `routes`.

```sh
podbag kube contexts
podbag kube counts --context dev -A
podbag kube list pod --context dev -n apps
podbag kube inspect pod web --context dev -n apps
podbag kube list route --context ocp -n apps
podbag kube migrate pod web --from dev --to staging --from-namespace apps --to-namespace review
```

- `migrate` reads the source, creates the destination resource and verifies it.
- `migrate` does not copy Routes. A Route's host belongs to its cluster. Create a new
  Route in the destination cluster.
- `--uid` requires that exact source object. Use the UID from an earlier inspection.
- Without a namespace flag, that context's default namespace applies.

#### Volume and HTTP tutorial

- Install a local `.podbag` lesson. `run` does the exercise in a disposable volume.
- `--input response.json` gives your own response. `--input -` reads it from standard
  input.
- The CLI and the TUI share the installed module and its completion record.

```sh
podbag tutorial install volume-api.podbag
podbag tutorial status
podbag tutorial run practice --input response.json
podbag tutorial remove
```

- `podbag tutorial session` runs each step separately.
  - It reads one JSON action per line and writes one JSON response per line.
  - The HTTP URL from `serve` works until `end`, or until the session's input closes.

```sh
printf '%s\n' \
  '{"action":"start"}' \
  '{"action":"create","value":"practice"}' \
  '{"action":"save","value":"{\"message\":\"hello\"}"}' \
  '{"action":"serve"}' \
  '{"action":"request"}' \
  '{"action":"end"}' |
  podbag tutorial session
```

#### Training modules

- Training modules come from the catalog on podbag.dev:
  `https://podbag.dev/training/catalog.json`. A new module needs no new podbag.
- `podbag lab list` refreshes the list first. Podbag Desktop refreshes it at start, when
  Training opens, and with **Refresh**.
- Offline, the installed modules stay. The message says why the refresh failed.
- A refresh installs new and changed modules. It checks each file against the catalog's
  SHA-256. A finished module stays finished.
- A module in a format this podbag does not know is left out. A newer podbag shows it.

```sh
podbag lab list                        # refresh, then list the modules
podbag lab start container-network     # open the practice shell
podbag lab start container-network --tui   # do it in podbag tui
podbag lab install my-module.podbag    # a local module file
podbag lab remove container-network
```

- The TUI track (`--tui`, course modules only) opens `podbag tui` on the practice engine.
  `:` opens the training shell for CLI steps. `q` ends the session.

- `PODBAG_TRAINING_CATALOG` reads another catalog, for example a local copy of the site
  at `http://127.0.0.1:8000/training/catalog.json`. Other addresses must use HTTPS.

##### Course module files

- A course module (`podbag-course-v1`) is data: steps, the command of each CLI step, a
  check for each step, and step names in its languages.
- The learner runs the commands. podbag only reads the practice engine to check them.
- Commands are `podbag …` or `exit`. `{port}` is the attempt's port.
- `translations.en` needs `title`, `guide` and `url`. Guide URLs are on
  `https://podbag.dev/`.
- Checks:

| Kind | Fields | Passes when |
|---|---|---|
| `network-exists`, `network-absent` | `name` | the network is (not) listed |
| `volume-exists` | `name` | the volume is listed |
| `volumes-empty`, `containers-empty` | – | there are none |
| `container-running` | `name` | the container runs |
| `container-published` | `name`, `page` (optional) | it runs with `127.0.0.1:{port}->8080/tcp`; the page shows `page` within 5 s |
| `container-exited` | `name`, `code` | it exited with `code` |
| `container-absent` | `name` | it is not listed |
| `stdout-equals` | `text` | the command's output is `text` |
| `output-has-line` | `text` | a line of the output or the errors is `text` |
| `finish` | – | the last step: `exit` |
| `desktop-inspect-exited` | `name` | Desktop opened the exited container |
| `desktop-ports`, `desktop-browser` | `name` (`page` for the browser) | Desktop showed the ports / opened the page |
| `desktop-stop` | `name` | Desktop stopped the container |
| `desktop-inspect-volume`, `desktop-delete-volume` | `name` | Desktop opened / deleted the volume |

- A step may add `"ui": {"action": …, "name": …}`: how to do the step in a UI (Podbag
  Desktop or the TUI) instead of the command. The step keeps its `command`.
  - Released apps ignore `ui`, so a module with `ui` keeps its format.
  - The app ignores a `ui` it does not know (an unknown action, or a check the action
    cannot complete). The step then stays a command step.
  - `name` is the object: a container, image, volume or network name, with no spaces,
    at most 200 bytes. `{port}` needs the module's `port`. For `prune` it is one of
    `containers`, `images`, `volumes`, `networks`.
  - The action must fit the step's check:

| Action | Object | Checks it may complete |
|---|---|---|
| `start` | container | `container-running` |
| `stop` | container | `container-stopped`, `container-exited` |
| `restart` | container | `container-restarted`, `container-running` |
| `pause` | container | `container-paused` |
| `resume` | container | `container-running`, `container-published` |
| `remove` | container | `container-absent` |
| `logs` | container | `output-has-line`, `output-contains` |
| `inspect` | container, volume or network | `output-contains`, `output-has-line` |
| `pull` | image | `image-exists` |
| `remove-image` | image | `image-absent` |
| `create-volume` | volume | `volume-exists` |
| `remove-volume` | volume | `volume-absent` |
| `remove-network` | network | `network-absent` |
| `prune` | `containers`, `images`, `volumes` or `networks` | `containers-empty`, `volumes-empty`, `image-absent`, `network-absent` |

  - `desktop-*` steps need no `ui`. Their UI form is fixed: `desktop-inspect-exited`,
    `desktop-ports` and `desktop-inspect-volume` are `inspect`; `desktop-stop` is `stop`;
    `desktop-delete-volume` is `remove-volume`; `desktop-browser` opens the page in the
    browser.

##### Version 2 (`podbag-course-v2`)

- Everything in v1, and:
  - more checks (below),
  - `files`: up to 8 text files, 16 KiB in all, written into the practice directory when
    the session starts (a `Dockerfile`, a `compose.yaml`).
    - Paths are relative: names of `A-Z a-z 0-9 . _ -`, joined by `/`, without `..`.
    - They cannot start with a name the session uses: `bin`, `run`, `data`, `config`,
      `ui`, `docker`, `api.sock`, `disk.img`, `console.log`, `verified` (any case).
    - A file is never written over something that is there, or through a link.
    - `{port}` in a file is the attempt's port.
  - steps with `docker …` commands. The practice shell's `docker` runs the Docker CLI
    against the session's engine, and podbag checks the step. It needs the Docker CLI (and
    the Compose plugin for `docker compose`).
    - A docker command has no global options before its command (`-H`, `--context`,
      `--config`) and no `docker context`: it always talks to the practice engine.
    - Windows practice sessions have no Docker CLI, so podbag on Windows leaves these
      modules out.
- `{port}` also works in check values. Only a step that publishes `127.0.0.1:{port}:…`
  gets a new port when the old one is in use.
- A podbag without v2 leaves v2 modules out of the Training list.

| Kind | Fields | Passes when |
|---|---|---|
| `image-exists`, `image-absent` | `name` | an image has (no image has) the tag; `busybox` means `docker.io/library/busybox:latest` |
| `container-created`, `container-stopped`, `container-paused` | `name` | the container is in that state |
| `container-healthy` | `name` | its health check says healthy, within 30 s |
| `container-restarted` | `name`, `count` | it restarted at least `count` times, within 20 s |
| `container-in-network`, `container-not-in-network` | `name`, `network` | it is (not) attached |
| `volume-absent` | `name` | the volume is not listed |
| `output-contains` | `text` | the output or the errors contain `text` |
| `file-exists` | `path` | the file is in the practice directory |

### podbag tui

- Four lists: containers, images, volumes and networks. The selected one's details show
  under the list.
- The lists change as the engine's events come. Without events, they are read every 2
  seconds.
- It fits a terminal of 80×24.
- The top line shows the engine. On macOS, with podbag, it also shows the VM's state
  (running, sleep mode, starting or stopped). It reads the state from files, so it never
  wakes the VM.
- The top line also shows where the `docker` command goes, for example
  `docker → Docker Desktop`. It is hidden when the docker CLI is not installed.
- When a newer podbag is out, the bottom line says "Update x.y.z available".
  `PODBAG_NO_UPDATE_CHECK=1` turns the check off.

| Key | What it does |
|---|---|
| `a` or `F2` | Open the actions menu from a resource list |
| `1`–`4`, `Tab`, `←` `→` | Switch the list |
| `Alt+←`, `Alt+→` | Revisit lists, details, Kubernetes resources and tutorial modules |
| `v` | Create a named volume from Volumes |
| `R` | Run a container from Containers or from the selected image in Images |
| `I` / `S` | Browse the selected image’s tags, files and layers / scan the image |
| `M` | Import images from Docker on the podbag Images tab |
| `V` | Start or stop the local podbag VM. Stopping asks for confirmation |
| `F5` | Refresh the current resources |
| `F6` / `F7` / `F8` / `F9` | Open Kubernetes / migration / tutorials / settings |
| `F10` / `F11` / `F12` | Open models / extensions / builders |
| `b`, `[`, `]` | Show or hide the sidebar, make it narrower or wider |
| `↑` `↓`, `PgUp` `PgDn` | Move |
| `Enter` or `i` | All details (inspect) |
| `s`, `x`, `r` | Start, stop, restart a container |
| `l` | Logs, as they come |
| `e` | A shell in the container, then back to the TUI |
| `d` | Remove (it asks first) |
| `p` | Pull an image (in Images). `Tab` changes where from |
| `c` | Remove all that is not used (it asks first) |
| `/` | Search. `Esc` clears it |
| `E` | Switch between podbag and Docker. The choice is saved |
| `D` | Point the `docker` command at podbag, or back (it asks first) |
| `m` | Mouse on or off |
| `?` | All keys |
| `q` | Quit |

With mouse capture on, click a dashboard button to open it. In searchable menus,
double-click a row to open it, or select it with one click and click **Enter**.
In multiple-selection menus, click the rows you want, then click **Enter**.
Click **Esc** to go back.

Use `Alt+Left` and `Alt+Right` to revisit lists, details, logs, Kubernetes
resources and tutorial modules. Opening a history entry reads its current
data. In logs, `w` wraps long lines and `f` toggles follow. Press `N` to
read the last 50 task results. Settings lets you clear this history and choose
whether routine messages appear. Errors always appear.

#### Actions

- Press `a` from any resource list.
- Type part of a menu entry to filter it.
- Use the arrow keys and `Enter` to choose it. `Esc` goes back to the resource list.

| Entry | What you can do |
|---|---|
| Run container | Create and start a container on the selected engine. From Images, the form starts with the selected image. Set the name, ports, environment, mounts, command, restart policy and automatic removal. A missing image is pulled first. The new container opens in Logs |
| Image details (tags, files and layers) | Browse image aliases and repository digests, compare stored and original sizes, see file owners and jump from a file to the layer that created it. File and layer reports depend on engine support |
| Scan image | Run local Trivy on the selected engine’s image. Browse packages and findings by severity. From Images the scan uses the selected row |
| Models | Start or stop a private Ollama runner, pull a model, generate text and unload the model. Esc during a download or generation stops the runner. Quitting the TUI stops its runner |
| Extensions | Install a local manifest, enable or disable the extension, view its content, change engine-summary permission or remove it. Desktop and TUI share installed extensions and models |
| Create volume | Create a named volume on the selected engine |
| Pull image / Log in | Choose a registry, sign in, search Docker Hub or pull a reference |
| Import from Docker | With Podbag selected, copy one or more tagged images from Docker. Press `Space` to mark tags and `Enter` to review |
| Kubernetes | Install, inspect, reset or remove the local Kind cluster. Choose a version, node count and, on macOS, a provider. To browse resources, choose a context, current or all namespaces, and Pods, Services, Deployments or PVCs. On OpenShift, open a Route in the browser or inspect its current definition. Local cluster jobs continue when you leave the progress screen. Reopen Kubernetes or Settings → Local Kubernetes to see the result. Filter rows, inspect JSON or refresh |
| Migrate | Browse all local engines or select a source. Choose a resource and destination. For Kubernetes, choose the destination namespace. Review the transfer, follow its progress and verify the destination |
| Tutorials | Browse installed and available courses, search translated steps and commands, refresh the catalog and manage installations. Open a study guide, launch CLI or TUI practice, or install a local `.podbag` lesson, create a practice volume, edit JSON, serve it over HTTP, read the response and remove the module. `Ctrl+S` saves the file |
| Settings | Connect to an engine, inspect it, check for updates, install an update, open a host shell or the project page. Set the terminal language and theme. Manage sign-in startup when Podbag Desktop is installed |
| Settings → Virtual machine | With Podbag selected on macOS or Windows, inspect, start, stop or restart the VM. On macOS, change CPU, memory and idle timeout. Choose whether to restart immediately or apply the changes at the next start |

- Open Settings directly with `podbag tui --settings`. Type a setting name or a related term to find controls, including VM resource and network fields. The VM summary shows the running container count, CPU use and memory when the host reports them.
- Use **Terminal command** to manage the standalone CLI. **Updates** reports and updates the installed Desktop package and CLI. **System tray** starts the installed native tray. The tray can reopen the TUI after its terminal closes. Use **New terminal window** to open a host terminal. Press `t` on a running container to open its shell in a new window, or `e` to use the current one.
- In **Settings** (`F9`), **Builders** manages Buildx builders for the selected local endpoint.
  With the local Podbag engine selected, edit and validate `config.toml`, change bridge and DNS defaults,
  or configure idle image compression. Registry proxy settings are available on Linux and macOS.
- On macOS, **Settings → VM storage** grows or moves the stopped VM’s disk.
  **Shared folders** changes host folders for the next start or an immediate restart.
  **Synchronized shares** lists conflicts and supports adding, syncing and removing shares on the running VM.
- Multiline fields use `Ctrl+S` to accept the text. Use **Apply** to save an engine setting.
- Kubernetes uses `kubectl` on the TUI host.
- In a detail or command dialog, `y` copies the text when the terminal allows clipboard
  writes (OSC 52).
- The terminal appearance and installed lessons are saved in the Podbag UI
  configuration folder.

#### The engine

- In **Actions → Settings → Engine → Connect**, choose any supported engine or context.
- `E`, or a click on the engine's name, switches between podbag and Docker. From a socket,
  it goes to podbag.
- The choice is saved in `ui.json`, so the next `podbag tui` and the desktop app use it
  too.
- The shell (`e`) is `podbag exec -it <container> sh` with podbag. With Docker, it is
  `docker exec -it <container> sh`. Without the docker CLI, there is no `e`.
- With Docker, pause (`p`), rename (`n`), stats and top show, because Docker has them.

#### The docker command

- `D`, or a click on `docker → …`, points the `docker` command at podbag. It asks first.
- It makes a docker context named `podbag` and uses it. The context in use before is
  saved in `ui.json`. Other contexts stay as they are.
- At podbag, `D` goes back to the context before (`default` when none is saved).
- When `DOCKER_HOST` is set, contexts do not apply. Shells that set it keep using it.
- `podbag system docker status|use|restore` does the same in a shell.

#### Pull

- `p` in Images opens the pull form.
- `F2` searches registry services by name or host. `F3` opens login for the selected service.
  The TUI masks passwords and sends them to the login command through standard input.
- `Tab` cycles through the registry presets and the custom registry. `Shift+Tab` goes back.
- The form shows who is logged in there. It reads the docker CLI's logins. It never shows
  a password.
- ECR, GAR, ACR and custom registries need a host. Type it, then press `Enter`.
- ECR, GAR and ACR also show the command to log in.
- A short name gets the registry's host: `me/app:1` from GitHub is `ghcr.io/me/app:1`.
- From Docker Hub, typing searches Docker Hub when the engine can search. podbag can.
  `↑` `↓` choose a result. Press `Enter`, then enter a tag or accept `latest`.
- The pull sends your login for that registry to the engine.

#### The mouse

- Click a tab to switch the list. Click a row to select it.
- Double-click a row to see all its details (like `Enter`).
- Click a key at the bottom to do what the key does.
- Click Yes or No in a question.
- The wheel scrolls the list, the details and the logs.
- While the TUI has the mouse, the terminal does not select text. To select text, hold
  `Shift` while you drag. Some macOS terminals use `Option` instead, for example iTerm2.
  In Terminal.app, View > Allow Mouse Reporting (`⌘R`) gives the mouse back to the
  terminal.
- `m` turns the mouse off and on. `podbag tui --no-mouse` starts with it off.

### podbag-desktop

- A window with Containers, Images, Volumes, Networks, Training, Kubernetes, Migrate and
  Settings.
- **Practice containers** and **Practice volumes** are under **Training** in the sidebar.
  They stay there when the module list is folded.
- The search box on the **Training** page finds a module by its id, its title in any
  language, a step's name or a step's command (for example `podbag logs`). A card that a
  step matched names that step.
- While a practice session runs, **In progress** shows beside **Training** in the
  sidebar, or a green dot where the sidebar is too narrow. The module's card shows its
  step, for example **In progress · 2/10**. The window checks every minute, and every
  5 seconds on the Training and practice pages.
- Open **Volumes → Create volume** to add a named volume on the selected engine.
- Open **Kubernetes** to see the **Clusters**: Podbag's local cluster and the contexts of
  the host kubeconfig. **State** tells whether each cluster's server answers
  (**Connected** or **Not reachable**). Select a cluster to browse its resources, and
  select **Kubernetes** in the sidebar to return to the list. A cluster that does not
  answer shows kubectl's message and a **Clusters** button back to the list.
  **Current context** follows the active kubectl context. The selector applies only to
  Podbag and works while the selected container engine is offline.
- Install `kubectl` on the desktop host. Browse Pods, Services, Deployments and
  persistent volume claims in the context's namespace or select **All namespaces**.
  Select a name to inspect its JSON. These views change nothing. To copy a resource to
  another cluster, use [Migrate](#migrate-between-engines-or-kubernetes-clusters).
- On an OpenShift context, a **Routes** tab also appears. It shows each Route's host,
  path, Service and TLS mode. Select a host to open its address in the browser.

![Available migrations in a Kubernetes namespace and resource counts in the sidebar](images/migration-overview-en.png)

- The top bar has the sidebar button, Back, Forward and Settings. Each list has Refresh.
- Each list has a search box, and the same actions as the TUI.
- A container's page has its details, its logs (as they come) and all its data.
- Select **Containers → Run container** to start a new container. Each image in
  **Images** also has **Run**, with the image filled in.
  - Give the image. A name and published ports (host:container, TCP or UDP) are optional.
    With no host port, the engine chooses one.
  - **More options** has environment variables (`KEY=VALUE`), volumes (a volume name or a
    full host path, then the path in the container, read-only if needed), the command, the
    restart policy and **Remove when it stops**.
  - The form checks ports, variables and paths before it sends anything.
  - When the engine does not have the image, the app pulls it first. It uses your
    registry login, as **Pull image** does.
  - Then the container's page opens with its logs. Errors from the engine show in the form.
  - It works with every engine: it uses the Docker API.
- With no containers, the window offers **Run container** and the terminal command.
- The tray item shows the engine's state and how many containers run. It has Open podbag
  and Quit. On macOS, it also has Start VM or Stop VM.
- On macOS, open **Settings → Linux VM** to start or stop the local VM and choose its
  CPU count and memory. Save applies the values at the next boot, including a wake from idle.
- Closing the window keeps the tray item. Quit ends the app.
- While the window is closed, the app asks the engine nothing. So it keeps no VM or
  service awake. On macOS, the tray still shows the VM's state: it reads it from files.
- Open shell opens a terminal window: Terminal on macOS, the first terminal found on
  Linux, a console window on Windows.
- Light and dark themes follow the system. Settings can change the theme.
- Languages: English, 한국어, 日本語, 简体中文, Filipino, Español, Tiếng Việt and Русский.
  The app follows the system language. Settings can change it.

#### Local development cluster

- Podbag Desktop packages include [Kind](https://kind.sigs.k8s.io/). If you run Desktop
  from a Cargo build, install `kind` on your PATH. Install `kubectl` and the Docker CLI on
  the desktop host. To use a separate Docker engine, select a local Docker context that
  runs Linux containers.
- Open **Kubernetes** and select **Add cluster** to open **Install local Kubernetes**.
  With a local cluster, the button reads **Manage local cluster**. The installer also
  opens from **Settings → Local cluster**. Enter a Kubernetes release tag supported by Kind or keep the default.
  Choose the node count and select **Create cluster**. The first node is the control
  plane, and the remaining nodes are workers. The installer shows progress until creation finishes.
  You can close it and reopen it while the cluster is being created.
- The API server listens on loopback. The app stores the kubeconfig in its private
  `local-kubernetes` directory and includes that context in the cluster selector. Your
  normal kubeconfig and its current context are left alone.
- **Reset cluster** deletes the Podbag-managed cluster and recreates it with the same
  settings. **Remove** deletes it and its private kubeconfig. Both erase the local
  workloads and data. Podbag checks the original engine before deleting anything.

**Podbag VM on macOS**

- **Podbag virtual machine** is the default in the **Local cluster** form. Desktop starts its
  VM and uses a private Docker socket for the Kind operation. The Kubernetes API is
  available on the Mac's loopback address. The Docker CLI is required for Kind.
- Use an updated Podbag build and VM guest. The guest exposes its kernel modules
  directory and `/dev/kmsg` as read-only mounts to the Kind nodes. The ordinary Docker
  socket keeps its Mac folder-sharing rules.
- On Windows, use a separate local Docker engine. The Podbag app's WSL transport
  does not expose a Docker socket for Kind.

**Rootful Linux Podbag provider**

- Point the Docker CLI at an already configured local Podbag Unix socket. The engine needs
  cgroup v2 and dual-stack IPv4 and IPv6 bridge support. Start Desktop with
  `PODBAG_KUBERNETES_NATIVE=1` to create a cluster on that engine.
- The kernel must meet the kubelet's protected defaults. These include
  `vm.overcommit_memory=1`, `kernel.panic=10`, and `kernel.panic_on_oops=1`. Configure
  the engine host separately. Desktop uses `protectKernelDefaults` so the kubelet
  checks these settings during startup.
- The engine host must provide `/dev/kmsg`. Each Kind node receives a read-only mount of
  this device. The Kubernetes pods use the containerd bundled in the Kind nodes, unless
  you choose Podbag as the pod runtime.

**Podbag as the pod runtime (experimental)**

- Choose **Podbag** under **Pod runtime** in the form, in the TUI, or use
  `podbag kube create --runtime podbag`. containerd stays the default.
- Each node of the stock Kind node image gets four read-only mounts: the podbag program,
  a systemd unit that runs `podbag cri serve`, a kubelet setting that starts it, and an
  empty unit file that turns containerd off. The kubelet then uses podbag's CRI socket.
  No node image is built.
- It needs the Podbag VM on macOS, or the rootful Linux Podbag provider above. On Linux
  the nodes run your podbag program, which must be the static podbag CLI of the release
  files (`podbag-<arch>-linux`). Set `PODBAG_BIN` to it if Desktop finds another one.
- Each creation and reset downloads the system images (about 560 MB), because the node
  image keeps them in containerd's store only. The creation needs the network.
- Reset keeps the runtime. `podbag kube status` shows it as `runtime`, and
  `kubectl get nodes -o wide` shows `podbag://` as the container runtime.

#### Image security analysis

Open an image's **Security** tab and select **Scan image** to see installed packages and
known vulnerabilities by severity. Install [Trivy](https://trivy.dev/docs/latest/getting-started/installation/)
and make its executable available to Podbag Desktop.

Podbag exports the selected image by its full ID to a temporary archive and gives the archive
to local Trivy. The scan uses the image already on the selected engine and uses no registry
credentials. Podbag removes the temporary archive and report after the scan. If the engine
sends no data for 2 minutes during the export, the scan stops with an error.

Trivy keeps its databases in a `trivy` folder in Podbag Desktop's cache folder:
`~/Library/Caches/io.github.steelcrab.podbag/trivy` on macOS,
`~/.cache/io.github.steelcrab.podbag/trivy` on Linux (or under `$XDG_CACHE_HOME`) and
`%LOCALAPPDATA%\io.github.steelcrab.podbag\trivy` on Windows. Podbag does not pass your
Trivy environment variables or settings, so Trivy uses only this folder.

- The first scan downloads the vulnerability database, so it needs network access.
- Each database has a next-update time, at most a day after it was built. After that time,
  the next scan downloads the database again. Before that time, a scan works without
  network access.
- An image with Java archives also needs the Java database. Trivy downloads it on the first
  such scan and keeps it for 3 days.
- Desktop runs Trivy with `--offline-scan`. This only stops online lookups of dependencies.
  It does not stop the database downloads.
- If a needed database is missing or out of date and Trivy cannot download it, the scan
  fails and shows no results. Desktop shows "Trivy could not scan this image." Connect to
  the network and scan again.

#### Desktop extensions

Open **Extensions** and select **Install manifest** to install a local UTF-8 JSON file.
New extensions are disabled. Use **Enable** to show a view, **Disable** to hide it, or
**Remove** to delete the installed copy. The original file stays in place.

Podbag supports its own manifest version 1. Save this example as a JSON file and install it.

```json
{
  "apiVersion": 1,
  "id": "example.workspace-checklist",
  "name": "Workspace checklist",
  "version": "1.0.0",
  "description": "Review local resources before changing the workspace.",
  "permissions": ["engineSummary"],
  "content": [
    { "type": "heading", "text": "Before you change a workspace" },
    { "type": "text", "text": "Review your current containers and volumes." },
    { "type": "list", "items": ["Stop the containers you intend to replace.", "Check which volumes contain data to keep."] },
    { "type": "code", "text": "podbag ps" },
    { "type": "engineSummary" }
  ]
}
```

- The ID starts with a lowercase letter and uses up to 64 lowercase letters, digits,
  periods or hyphens. IDs are unique. Remove an installed manifest before replacing it.
- The name fits in 120 characters, the version in 40, and the description in 2,000.
  Files can be up to 128 KiB and contain 1 to 40 blocks. The app keeps up to 64 extensions.
- Heading blocks accept up to 120 characters. Text and code blocks accept up to 8,000.
  List blocks have 1 to 40 items of up to 1,000 characters each.
- The optional `engineSummary` permission authorizes a single matching block. After
  enabling an extension, explicitly allow summary access to display only the current
  counts of containers, images, volumes and networks. Disabling clears that grant.
- The host renders text, code, lists and counted summaries directly. Extending the app
  with scripts, HTML, external links, files, commands or network requests is unsupported.
  Docker Desktop extension bundles and manifests use a different format.

#### Local models

Install [Ollama](https://docs.ollama.com/) and make its executable available to Podbag Desktop.
Open **Models** and select **Start runner**. Podbag starts its own Ollama process on a
loopback port with cloud features disabled. It uses a separate model folder in Podbag
Desktop's application data. Startup never downloads models.

Enter a model name from the [Ollama library](https://ollama.com/library), such as
`smollm2:135m`, and select **Pull model**. The download must fit on disk. Running a
model needs enough RAM or GPU memory for the model and its working data. The text
generation form uses local Ollama models such as the library's GGUF text models.
It sends one prompt per run and generates up to 512 output tokens.

**Unload** frees a model's working memory. **Stop runner** interrupts active work and
stops the process. Quitting Desktop also stops it. Downloaded models remain available
the next time you start the runner. The runner is off until you explicitly start it
in each Desktop session.

#### Engine switch

- Select the browsing engine in **Settings → Engine**. Migration uses its own source and destination.
- **Settings → Engine → Compress idle images** (podbag only) turns
  [image compression](#compression) on or off with `podbag system compression`. On macOS
  it saves the setting in the VM. The app also asks once, after an install or an update,
  whether to turn it on. While the VM is off, the switch waits for it: reading the
  setting would start the VM.
- **Images** shows a compressed image's size on disk with the compression icon, and how
  much smaller it got. Its details show both sizes.
- The choice is saved in `ui.json`. `podbag tui` uses the same choice.
- Switching reloads the lists. The app never starts Docker. When Docker does not answer,
  it says so: "Docker is not running. Start Docker Desktop."
- With Docker, Open shell runs `docker exec -it <container> sh`. It is hidden when the
  docker CLI is missing. Pause, rename, stats and top show when the engine has them.
- The tray shows the engine in use.

#### Sidebar

- Drag its edge to change its width (160–360 px). A double click sets it back.
- The sidebar button in the top bar makes it a narrow rail of icons. Keys: `⌃⌘S` on
  macOS, `Ctrl+B` elsewhere.
- Below about 720 px it becomes a rail by itself. It comes back when there is room.
- The edge works with the keyboard: arrow keys change the width, `Home` and `End` go to
  the limits, `Enter` hides or shows the sidebar.
- The app keeps the width and the rail choice.
- Back and forward: the buttons in the top bar, `⌘[` `⌘]` on macOS, `Alt+←` `Alt+→`
  elsewhere. `⌘K` or `Ctrl+K` goes to the search box.

#### VM card and status bar

- The VM card (podbag on macOS and Windows) shows the VM's state, running containers,
  CPU and memory, and Start or Stop. It reads `podbag vm status --json`, which wakes
  nothing. It updates only while the window shows.
- The status bar shows podbag's version, a new version when one is known, a Terminal
  button, the engine's state, "N of M running", the VM's memory and where the `docker`
  command goes.

#### Settings

- Settings opens from the sidebar, from the tray (Settings…), with `⌘,` on macOS and
  with `Ctrl+,` elsewhere.
- Search settings by name or a related term. Use the arrow keys to move through results,
  Enter to open a setting, and Escape to clear the search.
- In **Notifications**, choose whether routine tasks show popups. Errors always show.
  The toolbar bell opens the latest 50 messages from this session. Clear the list
  from the history dialog.
- In **Engine**, open **Engine configuration** to read or edit the selected local
  Podbag engine's `config.toml`. **Validate** checks the text without saving. **Apply**
  validates and saves the file. If it changed since it was opened, the editor keeps
  your draft and reports a conflict. Environment variables still take precedence.
  Opening the editor can start the VM on macOS or Windows.
- Virtual machine (podbag on macOS): the state, the settings in use, uptime and disk use.
  Start, Stop and Restart. CPUs, memory and the idle power-off time (0 = never). Apply
  saves them with `podbag vm set`.
  - The state is **Sleep mode** after the VM powered off when idle. The sidebar, the
    tray menu and the page of a view that needs the engine say so too.
  - When the VM runs, Apply asks: Restart now (it says how many containers stop) or At
    the next start.
  - When an environment variable (`PODBAG_VM_CPUS`, …) sets a value, the app says so.
  - Windows: the state, Start and Stop only. WSL's CPUs and memory are set for all
    distributions in `.wslconfig`. podbag does not change them.
- Updates: the app's version, its podbag's version and, when there is one, the version
  of a separate podbag for the terminal. Check for updates. The app also checks when the
  window opens, at most once a day. While the window is closed, it asks nothing.
  - Update podbag first updates a separate terminal podbag (for example from
    `install.sh`) with `podbag upgrade --yes --version <latest>`. When its folder needs
    administrator rights, the app shows the CLI upgrade command with Copy,
    Open terminal and Update the app now.
  - Then an app from a release package installs its new package and starts again. The
    package carries the app's own podbag, so both change together.
    - The package must match the release's `SHA256SUMS`.
    - macOS: the new `podbag.app` is unpacked next to the old one. Its version and
      signature are checked, then it takes the old one's place. The app's folder must be
      writable (`/Applications` is, for an administrator). A running VM keeps the old
      engine until it restarts or powers off when idle.
    - Linux: `pkexec apt-get install` (.deb) or `pkexec dnf install` (.rpm). The system
      asks for the administrator password. On Arch, [install the new package](build.md#install-a-package)
      manually with `pacman -U`.
    - Windows: the app ends, `msiexec` installs the .msi, and the new app starts.
  - An app built from source cannot update itself. Update podbag then updates the podbag
    it uses, and Open releases opens the release page.
  - When the app was updated another way (`apt`, `dnf`, a new .msi) and a separate
    terminal podbag is older than the app, a notice offers Update. It runs
    `podbag upgrade --yes --version <the app's version>`. Not now hides it until the next
    app version.
- Terminal command (an app from a release package): what a terminal runs for `podbag`.
  - The app's podbag: the command leads to the podbag in the app, so it changes when the
    app is updated.
  - A separate podbag (for example from `install.sh`): Update in Updates updates it.
  - Not installed: Install makes the command. When the app opens and finds no `podbag`,
    a notice offers Install too. Not now hides the notice; Install stays in Settings.
    - macOS and Linux: a link `/usr/local/bin/podbag` to the app's podbag. When the folder
      needs administrator rights, macOS shows its password dialog and Linux asks through
      pkexec. Removing the Linux package removes the link.
    - Windows: the app's folder is added at the end of the user's `Path`. New terminals
      find `podbag.exe`.
    - macOS: open the app from the Applications folder first. An app opened from a
      download runs from a moving copy, and a link to it would break.
- The tray shows "Update available (x.y.z)…" when one is known. It opens Updates.

#### Pull panel

- Pull image on Images opens it. `⌘⇧P` (macOS) or `Ctrl+Shift+P` opens it from any
  page.
- One field: type to search Docker Hub, or paste a full reference. `↑` `↓` move, `Enter`
  pulls, `Esc` closes.
- A search result asks for the tag (`latest` first), then pulls.
- When the engine cannot search, the panel says so. Type the full name.
- Open the registry picker and search by service name or server. Choose **My registry**
  to use any other Docker/OCI image registry supported by your engine. Enter the full
  server name and optional port, then the repository and tag or digest.
- Presets include Docker Hub and Hardened Images, GitHub, GitLab, Quay, Amazon ECR
  (private and public), Azure Container Registry, Microsoft Artifact Registry, Google
  Artifact Registry (including gcr.io), DigitalOcean, Oracle Cloud, Oracle Container
  Registry, IBM, Alibaba, Tencent, Huawei, Scaleway, OVHcloud, Red Hat, SUSE, Kubernetes,
  NVIDIA NGC, Chainguard and Cloudsmith. Harbor, JFrog Artifactory, Sonatype Nexus and
  GitLab Self-Managed accept your installation's hostname. The Docker import list uses
  that hostname to identify its images.
- For Alibaba Cloud, search for **Alibaba ACR** or **Aliyun**. Copy the login server
  from your instance in the Alibaba Cloud console. Personal and Enterprise Edition
  servers, including regional and VPC endpoints, are recognized in the import list.
- Log in asks for a user and a password or token. The password goes only to the login
  program's stdin. The app does not keep it or show it. ECR, Google Artifact Registry
  and ACR show their cloud's login command. For ACR, enter the full login server
  (such as `contoso-hash.azurecr.io`). Sign in with `az acr login --name contoso`.
- A private pull sends the login only to an engine on this computer.

#### docker command

- When `docker` goes to another engine (for example Docker Desktop), a banner says so:
  what you run in a terminal does not show here.
- Use podbag for docker points the `docker` command at podbag with podbag's own docker
  context. Other contexts stay as they are. The banner, the status bar, Settings and the
  tray all offer it. Switch back goes to the context in use before.
- When `DOCKER_HOST` is set, shells that set it do not follow the switch. The app says so.
- Without the docker CLI, the app says so and hides the switch.
- Import from Docker (on Images) copies chosen images from Docker to podbag. It only
  reads from Docker.

### Build the desktop app

- It is a separate program in `desktop/`. It draws its own window with the GPU
  (wgpu: Metal, Direct3D 12 or Vulkan, with OpenGL as the fallback), with no web view.
  The `podbag` binary does not carry it, and `cargo build` leaves it out.
- It is three crates: `ui/` (the UI layer), `desktop-core/` (the engine and system
  calls) and `desktop/` (the app).

```sh
cargo build --release -p podbag-desktop
./target/release/podbag-desktop
```

- On Linux, the tray item is the `linux-tray` feature. It builds on GTK 3, and at run
  time it needs an app indicator library (libayatana-appindicator3-1):

```sh
sudo apt install libgtk-3-dev
cargo build --release -p podbag-desktop --features linux-tray
```

- Without the feature there is no tray item, and closing the window quits the app.
- `--mock` (or `PODBAG_DESKTOP_MOCK=1`) runs it on sample data, with no engine.
  `PODBAG_MOCK_SCENARIO` picks the case (`default`, `empty`, `vm`, `offline`, `docker`)
  and `PODBAG_MOCK_LANG` the language.
- Its tests run without a window or a GPU:

```sh
cargo test -p podbag-ui -p podbag-desktop-core -p podbag-desktop --all-features
```

- `cargo run -p podbag-desktop --example snapshots -- <folder>` draws each page on the
  sample data to PNG files (it needs a GPU, but no window).

- It finds the `podbag` program in this order:
  1. `PODBAG_BIN`.
  2. Next to itself.
  3. `PATH`, then `~/.local/bin`, `~/.cargo/bin`, `/usr/local/bin`, `/opt/homebrew/bin`
     and `/usr/bin`.
- Each release has packages: a `.zip` with `podbag.app` for macOS, an `.msi` for
  Windows, and `.deb`, `.rpm` and `.pkg.tar.zst` packages for Linux. See [Install](../README.md#install).

#### Its name: podbag

- The executable is `podbag-desktop`, so that it does not take the place of the `podbag`
  command in the same folder. The name people see is podbag.
- macOS: build `podbag.app` (the name podbag in the menu bar and the Dock, and its icon):

```sh
desktop/bundle-macos.sh            # target/release/podbag.app (debug: add "debug")
open target/release/podbag.app
```

- To include the CLI and its Linux guest, build the guest first and use `--with-cli`.
  Rebuild this bundle to update the included CLI and keep the app signature valid.

  ```sh
  dev/vm.sh up                     # set up the Linux build VM once
  dev/vm.sh run dev/macos/build-guest.sh
  desktop/bundle-macos.sh release --with-cli
  ```

- Run bare, the executable's menu says About, Hide and Quit podbag, but macOS shows
  `podbag-desktop` as the menu bar's title and in the Dock. Only a bundle changes that.
- Linux: `desktop/podbag.desktop` is a desktop entry named podbag. Copy it to
  `~/.local/share/applications/`.

#### Its icon

- The desktop icon shows a white bulk bag on a lilac background (`#8B65BF`). Four short
  loops frame the rounded opening. Two oval eyes mark the front of the bag.
  The bag artwork is in `desktop/icons/bulk-bag.png`.
- The macOS menu bar shows the same bag in a single color that follows the menu bar appearance.
- At 16 and 32 px the bag takes more of the square, so it stays readable.
- `desktop/icons/make-icons.sh` makes every icon file again (macOS: Swift and `iconutil`).

### What is hidden

- Both UIs check which features the engine supports at startup and hide unavailable actions.

## Swarm mode

### Run Nginx on one node

Run these commands under the same account. Podbag starts each replica as a container.
`podbag ps` shows its running state and task name.

```sh
podbag swarm init
podbag service create --name web --replicas 1 nginx:alpine
podbag ps
podbag service scale web=3
podbag ps
podbag service scale web=10
podbag ps
```

`--replicas` defaults to one. Use `podbag service scale web=0` to stop every replica
and retain the service. On a disposable manager, `podbag swarm leave --force`
removes the Swarm and its services.

### Manage a mixed Swarm

Linux release binaries include the SwarmKit node. A Podbag node runs its assigned
containers through its own Engine API. A manager stores the cluster state in
`<data>/swarmkit`. An enrolled node stays online after the CLI exits.
Starting the Podbag API service restores an enrolled node after reboot.

| Podbag command | Operation |
| --- | --- |
| `podbag swarm init` | Create a manager. Use `--advertise-addr` to select a reachable address. |
| `podbag swarm join` | Join a Docker Engine or Podbag manager with a role-specific token. |
| `podbag swarm join-token` | Show or rotate the worker or manager token. |
| `podbag swarm ca` | Show the root certificate or rotate the CA. |
| `podbag swarm update` | Update cluster settings, including manager autolock. |
| `podbag swarm unlock-key` | Show or rotate the manager unlock key. |
| `podbag swarm unlock` | Unlock a restarted manager. The command reads the key from stdin. |
| `podbag swarm leave` | Leave the cluster. A manager requires `--force`. |

For example, run the first two commands on the manager. Run the last command on
the worker using the manager address and the token displayed on the manager.
Use the `manager` token to enroll another manager.

```sh
podbag swarm init --advertise-addr 192.0.2.10 --autolock
podbag swarm join-token worker
podbag swarm join --token "$WORKER_TOKEN" 192.0.2.10:2377
```

Save the unlock key before restarting an autolocked manager. Use
`podbag swarm unlock-key --rotate` to replace it. Read
`podbag swarm <command> --help` for the options of each command.

A rootless node can run services on one host. Cross-host service networks and
the ingress routing mesh require rootful Linux nodes. For example, publishing
`18080:80` on a service makes port 18080 available on a worker even when
the task runs on the other node. Podbag nodes support separate control and data
addresses.

Podbag mounts Swarm secrets and configs read-only from tmpfs. A rootless worker
maps file owners through its configured subordinate UID and GID ranges.

Use the native `service`, `node`, `stack`, `config` and `secret` command groups
to manage the cluster. Add `--help` to a group or subcommand to list its options.

```sh
podbag node ls
podbag service ls
podbag service ps web
podbag service update --replicas 4 web
podbag service rollback web
podbag service update --limit-memory 64M --memory-swap 96M --oom-score-adj 100 web
podbag stack deploy --detach=false -c compose.yml example
podbag stack services example
podbag stack rm example
```

The manager stores the service's `--memory-swappiness` setting. Linux cgroup v2
has no per-container swappiness control. The memory-plus-swap limit and OOM
score adjustment apply to the container.

On a rootful node, create an attachable overlay for standalone containers.
Use `podbag network connect` and `podbag network disconnect` to change a
standalone container's attachments. A stopped container receives its configured
endpoints when it starts. Service-only overlays reject manual attachments.
A container created with `--network <overlay>` keeps that network until it is
removed.
When a bridge network and an overlay have the same name, `network rm` needs
the network ID.

```sh
podbag network create --driver overlay --attachable app
podbag run -d --name frontend --network app nginx:alpine
podbag run --rm --network app nginx:alpine wget -qO- http://frontend/
podbag rm -f frontend
podbag network rm app
```

On Linux, `cargo install --path . --locked --features embed-swarmkit` builds
a single executable using `patch` and the Go toolchain in `swarmkit/go.mod`.
A source build can place the Go companion next to the Rust executable. Release
CI embeds the same companion into the Linux binary, including the Linux guest
used by the macOS and Windows front ends.

```sh
cargo build --locked --bin podbag
sh dev/ci/build-swarmkit.sh "$PWD/target/debug/podbag-swarmkit"
bash dev/ci/native-swarm.sh target/debug/podbag
bash dev/ci/swarmkit-peers.sh target/debug/podbag
```

The macOS guest build uses Go to embed SwarmKit and includes the Linux VXLAN,
IPsec, IPVS and iptables components. An enrolled guest stays active when its
services have zero replicas.

The mixed-node test uses a disposable Docker Engine and private network
namespaces on Linux. It checks both manager and worker pairings. It also pauses
the leader in a three-manager cluster, checks that the other managers can
commit a change, and verifies that the returning manager receives that change.
The host needs sudo, dockerd, the Docker CLI, curl and jq.

### Docker Engine nodes in the same Swarm

Podbag nodes and Docker Engine nodes use the same SwarmKit protocol. Each one
can be a manager or a worker of a cluster that the other one created.

- Join with the token and address that the manager prints: `podbag swarm join`
  on a Podbag node, `docker swarm join` on a Docker node.
- A manager of either kind schedules tasks on both kinds of worker. Raft copies
  the cluster state to every manager.
- Plain overlays and the ingress routing mesh work between the two kinds of
  node. The data path port must be the same on every node.
- For encrypted mixed overlays, use a Docker Engine with the IPv4 IPsec fix,
  such as 29.4.2. Set the Docker node's data address to its control address.
  The Podbag node can advertise a separate data address.
- Docker Engine 29.1.3 uses the older four-byte IPv4 calculation. When using
  encrypted overlays with this release, set `PODBAG_SWARM_LEGACY_IPV4_SPI=1`
  in the environment of each Podbag node before starting it. All peers on the
  encrypted network must use the same calculation.

### When a node stops

- **A manager.** A cluster with three managers continues when one stops: the
  other two elect a leader. The returning manager receives the missed changes.
  With one or two managers, a stopped manager stops all changes. When most
  managers are lost for good, run `podbag swarm init --force-new-cluster` on a
  remaining manager. It keeps the services and makes a one-manager cluster.
- **A worker.** The manager marks a worker `down` about 15 seconds after its
  last heartbeat. It then starts the worker's tasks on other nodes that meet the
  service's constraints. `podbag node ls` shows the state.
- **A worker that never returns.** Remove it with `podbag node rm <node>`.
  The manager releases its tasks and overlay addresses.
- **A worker that lost only its connection.** Its containers continue to run
  until it connects again. Then it removes the tasks that the manager replaced.
  For a short time, a service can have more running containers than replicas.
  A worker removed with `node rm` cannot connect again: run
  `podbag swarm leave` on it, which removes its tasks, and join it again.

### Existing file-backed manager and Docker API

- `docker swarm init`, `docker service`, `docker stack deploy`, `docker secret`,
  `docker config` and `docker node ls` work through `podbag system service`.
- The manager runs services locally by default. A service can select one enrolled
  Podbag worker or distribute replicas across enrolled workers. Each worker runs its
  own Linux Podbag engine.

```sh
docker swarm init
docker service create --name web --replicas 3 -p 8080:80 nginx
docker service update --image nginx:1.27 web     # a rolling update
docker service rollback web
docker stack deploy -c compose.yml app
docker swarm leave --force                       # removes services, secrets, configs
```

Existing file-backed Swarms keep their services, node IDs and SSH worker
assignments. An initial `POST /swarm/init` on a fresh Docker API store creates
this kind of manager. For a new mixed cluster use `podbag swarm init`. The
public Docker API then reads and updates that SwarmKit cluster.

### Enroll a worker

- Install this Podbag version on both Linux hosts. Set up OpenSSH key access from the
  manager to the worker's Podbag account. Verify and save the worker's host key on the
  manager. Make sure `podbag system dial-stdio` is available in the SSH user's path.
- Run the manager's API service and the commands below under the same account. The
  worker uses its private Docker API socket over SSH. Enrollment uses the OpenSSH
  host and user keys. Docker's `swarm join` and join tokens are for SwarmKit peers.

```sh
worker_id=$(podbag swarm worker-add worker1 podbag@worker1)
docker node ls
docker service create --name web --replicas 2 --constraint "node.id==$worker_id" nginx
docker service ps web
docker service scale web=3
docker service rm web
docker node rm "$worker_id"
```

- An SSH config alias supports custom ports and key locations. Set `--ssh-config` on
  enrollment to use a specific OpenSSH config file. The manager uses that same
  configuration for task requests.
- A worker service uses one `node.id==ID` constraint with the worker's full ID. The
  worker pulls the image and runs the tasks. If a task is removed, reading or changing
  the service asks the worker to reconcile it again. Unreachable workers stay assigned
  to their services.
- A replicated service pinned to one worker supports rolling updates and manual
  rollback. Keep the worker constraint and replica count the same during the rollout.
  The worker stops each old task before starting its replacement. It honors
  parallelism, delay and monitor settings, and pauses at the first failed task.
- The worker retains the current rollout revision if SSH disconnects. Inspect the
  service after reconnecting to resume coordination with the same worker. A paused
  rollout can be retried or rolled back.
- Remove the services assigned to a worker before removing it. Remove the workers before
  leaving the manager's swarm.

### Distribute replicas across workers

Enroll workers, then set the worker-role constraint on a replicated service. Use the new
Podbag version on the manager and each worker in the pool.

```sh
docker service create --name jobs --replicas 4 --constraint 'node.role==worker' alpine sleep 3600
docker service ps jobs
docker service scale jobs=6
```

- New replica slots go to reachable workers. The manager prefers the worker that owns
  the fewest slots of that service. Worker name and ID break ties.
- Each slot keeps its assigned worker through manager restarts and changes to the
  replica count. Enrolling a worker gives new slots another destination.
- Use `docker node update --availability drain WORKER` to move that worker's replicas.
  The worker must confirm removal of its old tasks before another worker can start them.
  If every worker is drained, activate a worker to make the released slots available again.
- A disconnected worker may still be running its tasks. The manager reserves its slots
  until it reconnects and confirms removal. Use `docker service ps` or `docker service ls`
  to resume a pending drain. A manager restart preserves the pending drain and its slots.
  While one drain waits, the manager still replaces missing tasks on reachable workers
  and reassigns slots that other draining workers have confirmed stopped.
  The task list shows tasks from reachable nodes.
- Use `docker node update --availability active WORKER` to accept new assignments after
  a drain completes. Existing replicas keep their current placement. Remove pinned
  services before draining their worker.
- Drain a worker or remove its services before removing it. All
  assigned workers must be reachable to complete service removal. If a worker is
  disconnected, retry the removal when it reconnects. The manager stops starting tasks
  for the service while removal is pending.
- A rolling update or manual rollback keeps the replica count and assignments and
  updates one worker at a time. Worker rollouts require stop-first order and pause
  on failure. Automatic rollback remains available for local services.

### How it runs without a daemon

These three sections describe the file-backed manager. A node of a mixed Swarm
(`podbag swarm init`) uses SwarmKit's own state, overlay networks with DNS, and
secrets and configs on tmpfs, as [Manage a mixed Swarm](#manage-a-mixed-swarm) says.

- Each task is an ordinary podbag container, named `<service>.<slot>.<task id>`, with
  Docker's swarm labels. `podbag ps` and `docker ps` show them.
- A task restarts by the service's restart policy (`any`, `on-failure`, `none`), like any
  container with `--restart`.
- The swarm's state is in files under the data folder (`<data>/swarm`), so the service
  can stop and start again.
- Each API call that changes a service, and each read of services and tasks, compares
  the wanted tasks with the running containers: it starts missing tasks and removes extra
  ones. A task removed by hand comes back at the next `docker service ps`.
- A rolling update goes on after the update call returns. The API service does not stop
  while it runs. It follows `--update-parallelism`, `--update-delay`, `--update-order`,
  `--update-monitor`, `--update-failure-action` and `--update-max-failure-ratio`.
- `global` mode runs one task on the node.

### Networks and ports

- With the file-backed manager, an `overlay` network is a podbag bridge network with
  the same name. The `ingress`
  network is one too. Tasks of a service without networks join `ingress`.
- **As root**, a published port reaches every task: nftables rules send each new
  connection to a random task. It works from other hosts and from this host.
- **Rootless**, a published port reaches one task only (the first one).
- Names, in the `/etc/hosts` of each container on the network (there is no DNS server):
  - `tasks.<service>` names every task,
  - the service name is a virtual address that reaches every task (as root), or names
    the tasks themselves (rootless, or `--endpoint-mode dnsrr`).
- The rules follow the tasks at each API call. When a task restarts on its own and gets
  another address, the next `docker service ps` (or any other call) fixes the rules.

### Secrets and configs

- With the file-backed manager, they are files under the data folder, readable only by their owner (`0600`; owned by
  root as root). The API never returns a secret's data.
- A task gets each one as a read-only file: secrets at `/run/secrets/<name>`, configs at
  their target. The mode, user and group come from the service (default `0444`, root).
- Rootless, the files belong to root inside the container whatever user is given.
- Only the labels of a secret or config can change, as with Docker.

### Limits of the file-backed manager

- Jobs (`replicated-job`, `global-job`), worker failover, multiple
  managers, `--autolock`, secret drivers and templating.
- Worker services use node-local networking. Cross-host overlay networking, ingress
  publishing, custom networks, mounts, secrets, configs and streaming logs are unavailable
  for those services.
- Worker rollouts keep the same replica assignments and replica count. They update
  one worker at a time in stop-first order and pause on the first failed task. Use a
  separate update to scale the service. The manager can resume a pending revision
  after an SSH worker reconnects.
- Restart delays and windows: podbag's own restart timing applies.
- Registry logins sent with `--with-registry-auth`: tasks pull with podbag's own
  credentials.

## Kubernetes

### Start it

- `podbag cri serve` makes podbag the container runtime of a Kubernetes node. A kubelet
  talks to it over the CRI (the Container Runtime Interface), on a Unix socket.
- It runs as root, on Linux, for as long as the kubelet uses it. It is the one part of
  podbag that is a long-lived process.
- Containers do not depend on it: they keep running when it stops, and it finds them
  again when it starts.

```sh
sudo podbag cri serve \
  --socket /run/podbag/cri.sock \
  --cni-conf-dir /etc/cni/net.d --cni-bin-dir /opt/cni/bin \
  --cgroup-driver cgroupfs                      # or systemd: as the kubelet's driver
kubelet --container-runtime-endpoint unix:///run/podbag/cri.sock ...
```

- With k3s: start podbag first, with k3s's CNI folders, then k3s:

```sh
sudo podbag cri serve \
  --cni-conf-dir /var/lib/rancher/k3s/agent/etc/cni/net.d \
  --cni-bin-dir /var/lib/rancher/k3s/data/current/bin &
sudo k3s server --container-runtime-endpoint unix:///run/podbag/cri.sock
```

- `crictl` works too: `crictl --runtime-endpoint unix:///run/podbag/cri.sock ps`.
- Checkpoints need CRIU 4 (`criu`) on the node.

### How pods run

- A pod has no pause container. Its network, IPC and UTS namespaces are kept by bind mounts
  in `/run/podbag/cri/ns/<pod>`.
- A pod that shares one PID namespace (`shareProcessNamespace`) gets a tiny init process
  (`podbag __pause`) for it.
- A reboot empties `/run`, and the pods' namespaces go with it. When it starts,
  `podbag cri serve` reports each pod from before the reboot as not ready. The kubelet
  then stops that pod, makes it again and removes the old one, as with containerd.
- The network comes from the CNI plugins: the first configuration file in
  `--cni-conf-dir`, with its whole plugin list (port mappings included).
- Each container is a podbag container: `podbag ps` lists them, with names like
  `k8s_<container>_<pod>_<namespace>_<uid>_<attempt>`.
- Images are podbag's images: `podbag images` lists what the node pulled.
- Logs go where the kubelet says, in its format, so `kubectl logs` works.
- A pod with `hostUsers: false` gets a user namespace of its own, with the IDs the kubelet
  chose. Its root is an unprivileged user on the host.
- That user namespace is kept by a bind mount in `/run/podbag/cri/ns/<pod>`, with the
  others. The pod's network, IPC and UTS namespaces belong to it.
- Its containers see the image's files and their volumes with the pod's IDs, through
  idmapped mounts. A file that the container's root writes to a volume belongs to root
  (ID 0) on the host too.
- Image volumes show the image's files with the pod's IDs too. They stay read-only and
  noexec.
- seccomp, AppArmor and SELinux settings apply in such a pod as in others, to execs too.
- A mount with `mountPropagation` (`HostToContainer`, `Bidirectional`) is refused in such
  a pod. Kubernetes refuses privileged containers in it.
- `oci` handlers do not support user namespaces: such a pod on one is refused.

### Runtime handlers

- A RuntimeClass names a runtime handler. podbag's handler `""` is the default.
- `--runtime-handlers <file>` adds handlers from a JSON file.
- A `podbag` handler is podbag under another name.
- An `oci` handler runs the containers with an OCI runtime such as runc or crun: `path`
  (absolute), and `root` (default `/run/podbag/oci/<name>`) and `args` if needed.
- podbag still makes the pod, its network, the images and the logs. The runtime makes
  the container's processes, from a bundle in the container's folder.
- The keeper is the parent of each container's first process. No runtime process stays.
- A pod with an unknown handler fails to start: `no runtime handler "<name>"`.
- An `oci` handler's containers get the same security settings in the bundle: the
  seccomp profile (podbag's default, a `Localhost` profile, or none), the AppArmor profile
  (`process.apparmorProfile`) and the SELinux labels (`process.selinuxLabel`,
  `linux.mountLabel`). podbag relabels volumes before the runtime starts.
- A `Bidirectional` mount reaches the runtime as `rshared`, with `rootfsPropagation`
  `rshared`, as with containerd. Its host path must be on a shared mount.
- An image volume is mounted read-only and noexec on the host, in the bundle, and the
  runtime binds it into the container.
- `kubectl attach -it` reaches the terminal of an `oci` handler's container too.
- runsc (gVisor) is not tested. Each container is a sandbox of its own: one-container pods
  only, and no `kubectl port-forward`.

```sh
sudo tee /etc/podbag/runtime-handlers.json <<'EOF'
{"handlers": [
  {"name": "runc", "kind": "oci", "path": "/usr/sbin/runc"},
  {"name": "crun", "kind": "oci", "path": "/usr/bin/crun"},
  {"name": "fast", "kind": "podbag"}
]}
EOF
sudo podbag cri serve --runtime-handlers /etc/podbag/runtime-handlers.json ...
```

```yaml
apiVersion: node.k8s.io/v1
kind: RuntimeClass
metadata: {name: runc}
handler: runc
---
apiVersion: v1
kind: Pod
metadata: {name: web}
spec:
  runtimeClassName: runc
  containers:
  - name: web
    image: docker.io/library/nginx
```

### What works

- Pods and containers: create, start, stop, remove, status and lists, with filters.
- `kubectl logs`, `exec`, `attach` and `port-forward`. Exec and attach are served over SPDY
  and WebSocket, port forwarding over SPDY.
- `kubectl attach -it` and `kubectl run -it` reach a container's terminal (`tty: true`):
  the input, size changes, and the output as it comes.
- Leaving an attach keeps the container running. A new attach reaches the same terminal.
- With a terminal, `stdinOnce` does not end the container's input. A terminal has no end
  of input. containerd does the same.
- Output written before the attach does not show. `kubectl logs` has it.
- Probes: exec probes (ExecSync, with a timeout), and HTTP and TCP probes.
- Resources: CPU, memory, swap, cpusets, huge pages, and live updates of them.
- The reason `OOMKilled` when a container ran out of memory.
- Statistics of containers and pods, from their cgroups (`crictl stats`, `crictl statsp`).
- Security: users and groups, a read-only root, privileged containers, capabilities,
  `allowPrivilegeEscalation: false`, seccomp and AppArmor profiles and SELinux labels
  (see below), masked and read-only paths, kernel settings (sysctls), devices.
- Mounts, with host-to-container and bidirectional propagation.
- A `hostPath` that is not on the node becomes a folder (root's, mode 0755) when the
  container is created, as with containerd.
- A `Bidirectional` mount needs a host path on a shared mount (`findmnt -o PROPAGATION`).
  The kubelet's folder is shared. podbag does not change the host's mounts.
- A mount that a container makes below a `Bidirectional` mount stays on the host after the
  container stops, as with runc.
- Image volumes (`volumes[].image`), with or without `subPath`. They are read-only and
  noexec.
- An image that an image volume uses stays until its container is removed.
- Container events (GetContainerEvents).
- RuntimeClasses: podbag under other names, and OCI runtimes such as runc and crun.
- User namespaces for pods (`hostUsers: false`), on Linux 6.15 or later.
- Checkpoints of running containers, and restores from them (see below).

### Security profiles

- `RuntimeDefault` seccomp is podbag's default filter. No profile means no filter, as with
  containerd.
- A `Localhost` seccomp profile is a JSON file on the node, in the OCI or the Docker
  format. podbag reads it when it creates the container.
- The rules apply to the node's CPU type. Calls of other CPU types (32-bit calls on
  x86_64) fail with `ENOSYS`.
- With an `oci` handler, runc or crun makes the filter with libseccomp. Calls of CPU
  types that the profile does not list then get libseccomp's bad-architecture action.
- Unknown system call names are skipped, as with runc.
- A rule without argument conditions wins over the rules with conditions for the same
  call, as with runc and crun.
- `errnoRet` values above 4095 are refused.
- In a profile that denies by default, calls newer than the newest call it names fail
  with `ENOSYS`, as with runc.
- With `allowPrivilegeEscalation: false`, the profile starts just before the command.
  Without it, it starts before podbag switches to the container user, as with runc. Then
  the profile must allow `setgroups`, `setresgid` and `setresuid` too.
- Commands that `kubectl exec` starts get the same profile.
- Where AppArmor is on, a container runs under `podbag-default` when it asks for
  `RuntimeDefault` or for nothing. The profile is like Docker's `docker-default`.
- podbag loads `podbag-default` with `apparmor_parser` when `podbag cri serve` creates its
  first container.
- `podbag-default` takes signals from podbag, and from runc and crun: an `oci` handler
  stops a container with the runtime's `kill`.
- A `Localhost` AppArmor profile must be loaded on the node already.
- Privileged containers run without AppArmor, unless they name a `Localhost` profile.
- Where AppArmor is off, or `apparmor_parser` is not installed, a container that asks for
  no profile runs without it. A container that asks for `RuntimeDefault` or a `Localhost`
  profile is refused, as with containerd.
- Where SELinux is on, a container runs as `system_u:system_r:container_t:s0:cX,cY`.
- Each pod gets its own random pair of categories (`cX,cY`). Its containers share it.
- `seLinuxOptions` change the user, the role, the type and the level.
- The container's root filesystem, `/dev`, `/dev/pts`, `/dev/mqueue` and the pod's
  `/dev/shm` get the file label `system_u:object_r:container_file_t` with the same level.
- The image's files get the label `container_ro_file_t`: containers may read them, as
  with containerd and Podman.
- It needs the container-selinux policy.
- Volumes that the kubelet asks to relabel get the container's file label, with every
  file in them.
- Other host paths keep the host's labels, `Bidirectional` ones too, as with containerd.
- Image volumes from composefs images get the container's file label, like the root
  filesystem. The files of their images get `container_ro_file_t`.
- System folders such as `/`, `/etc`, `/usr` and `/var/lib` are never relabeled: such a
  mount is refused.
- Where SELinux is off, the labels are ignored, as with containerd.

### Checkpoints

- Checkpoints of running containers (`crictl checkpoint`, and the kubelet's checkpoint
  API), with CRIU. The container keeps running.
- The archive has CRI-O's layout: `checkpointctl show` reads it and names the engine
  CRI-O.
- A new container restores a checkpoint when its image is the archive's path
  (`crictl create`). Its log starts with the old container's log.
- A restore closes established TCP connections: the new pod has a new address.
- A restore trusts the archive. The restored processes keep the checkpointed
  credentials, capabilities and security settings, not the new container's
  `securityContext`. Restore only archives from a source you trust.
- The archive must be a file of root's that only root may write. A path that ends in a
  symbolic link is refused.
- The restored processes keep their AppArmor profile and their seccomp filter
  (`podbag-default`, podbag's default filter, or a `Localhost` profile). podbag loads
  `podbag-default` before a restore. Another AppArmor profile must be loaded on the node.
- Commands that `kubectl exec` starts get the new container's settings.
- Where SELinux is on, a restored process gets the new pod's SELinux label, with its
  categories, as with CRI-O. So it can use its new root filesystem, `/dev/shm` and image
  volumes.
- Image volumes are not in the archive. A restore mounts the new container's image
  volumes at the same paths.
- `kubectl attach -it` and `crictl attach -it` reach the terminal of a restored container.
- The containers of an `oci` handler cannot be checkpointed, and a pod of an `oci` handler
  takes no restore. The error names the handler.
- In a pod with `hostUsers: false`, containers cannot be checkpointed, and the pod takes
  no restore: CRIU would not keep the pod's user namespace and idmapped mounts.
- A restored container's mounts have no propagation: a restore that asks for
  `mountPropagation` is refused.

### What does not work

- Mount propagation (`mountPropagation`) in a pod with `hostUsers: false`.
- seccomp profiles that need a seccomp agent (`SCMP_ACT_NOTIFY`), and the `OCI` seccomp
  profile type.
- Checkpoints of containers that read input (`stdin: true`), share a PID namespace
  (`shareProcessNamespace`, `hostPID`), or have mounts with propagation.
- Checkpoints and restores of `oci` handler containers and of pods with `hostUsers: false`.
- Restores from OCI checkpoint images, and pod checkpoints (`CheckpointPod`, `RestorePod`).
- Recursive read-only mounts and user namespaces with an OCI runtime.

## macOS

### The VM

- podbag supports macOS on Apple Silicon only. It runs containers in an arm64
  Linux VM using Virtualization.framework and pulls `linux/arm64` images.
- The first command starts the VM in about half a second.
- The VM powers off 60 seconds after the last container. `podbag vm set --idle` changes
  this.
  - A command, a build or another Docker API request keeps it on while it runs.
  - An app that only watches the events (Docker Desktop, an editor) does not keep it on.
    Its connection stays open while the VM sleeps, and gets no events. When the VM starts
    again, the connection closes, so the app connects again and watches the new VM.
  - A request on a connection that stayed open starts the VM, and gets its answer.
- With no container, only a small standby process runs (under 2 MiB).
- This is the VM's sleep mode. The VM is powered off, not suspended: it keeps no memory,
  and the next container command starts it again. Podbag Desktop and the terminal
  dashboard show **Sleep mode**.
- With the VM running, `podbag run --rm --network none alpine true` takes about 8 ms, and
  the same `docker run` about 15 ms.

### Commands and files

- Commands run in the VM. Their output, exit code, signals and terminal size pass through.
- Only commands that read input (`-i`, or `load` without `-i FILE`) take the Mac's stdin.
- `-e NAME` takes the Mac's value of NAME.
- By default the VM shares `/Users` at the same path, so `-v ./src:/work` works from
  a folder under `/Users`. See [File sharing](#file-sharing) to change the folders.
- Paths outside the active shares are refused for bind mounts, builds, `save -o`,
  `load -i` and `--rootfs`.
- Named volumes live in the VM.
- Images, containers and volumes stay on a 64 GiB sparse disk, `~/.podbag/disk.img`.
- `podbag vm stop`, or logging out, powers the VM off cleanly.
- `podbag vm start`, `vm restart` and `vm status` start it, restart it and show its state.
  `vm status` wakes no VM.
- Containers cannot reach the VM's agent.

### VM storage on macOS

Open **Settings → VM storage** to see the active disk image, virtual capacity, ext4
capacity, and the space allocated on the Mac. Stop the VM before editing the disk.
Start a new VM once to create its data disk.

- **Grow disk** accepts a larger whole-GiB capacity up to 1 TiB. This is Podbag's
  limit for managed sparse images. Podbag keeps a private recovery copy before
  extending the disk image. The Linux guest grows ext4 at the next start. The storage
  panel shows a pending update until that succeeds.
- **Move disk** takes an absolute filename in an existing directory. The destination
  must support sparse files and hard links. Podbag verifies and syncs the copy before
  saving its location. The previous image remains available as a recovery copy.
- If the configured disk is unavailable, reattach its volume or restore the image
  at the saved path before starting the VM.

The same controls are available through `podbag vm storage`, `podbag vm storage grow GIB`,
and `podbag vm storage move PATH`. Each successful change reports its recovery copy path.

### File sharing

In Podbag Desktop, open **Settings → Virtual machine → Shared folders**. Enter an
absolute path, choose **Add folder**, and apply the changes. Use **Remove** to stop
sharing a folder. Changes take effect at the next VM start.

In the CLI, repeat `--share` to give the full list. Include `/Users` to keep it shared.
Use `--no-shares` to remove all shares.

```sh
podbag vm set --share /Users --share "/Volumes/My Projects"
podbag vm status --json
podbag run --rm -v "/Volumes/My Projects:/work" alpine ls /work
```

Restart a running VM before using a newly shared folder. Shared folders must exist
when saved and at startup. The list uses the original paths after resolving symlinks.
Use those paths in container commands. Folders cannot overlap or cover the VM's
system directories. A removable disk must be attached at VM startup to share its
folders. Remove the folders from the list when the disk is disconnected.

### Synchronized shares

A synchronized share keeps a copy of a macOS project on the Linux VM's disk. The
project must be inside one of the [shared folders](#file-sharing), because the VM
reads it through that folder. With the default list, any project under `/Users`
works. To synchronize a project somewhere else, add a folder that contains it to the
shared folders first, and restart the VM. A shared folder itself cannot be the
source; choose a folder inside it. Use **Settings → Synchronized shares** while the
VM runs, or use the CLI.

```sh
podbag vm sync add project "$HOME/projects/app"
podbag run --rm -v podbag-sync-project:/work alpine ls /work
podbag vm sync list
podbag vm sync now project
podbag vm sync remove project
```

Use the named volume to access the cached files. A bind mount from a shared folder
still uses VirtioFS directly. A share's source cannot overlap the source of another
synchronized share. Removing a share stops synchronization and keeps its cache volume.
If you later remove the source's folder from the shared folders, the share reports
an error and stops synchronizing until the folder is shared again.

The guest checks shares about every 15 seconds while it runs. It copies regular files
and directories in both directions, including renames and deletions. It preserves
ordinary Unix permission bits. It skips symlinks and special files. Each share's last
common version is saved on the VM disk so it can resume after a restart.

The share reports a conflict when two sides change a path differently. Both files
stay where they are. Resolve the conflict by making the affected paths match on
both sides. The next sync records the resolved version. Access the cache volume
with a container to inspect or edit its version.

Replaced or deleted regular files are kept in `.podbag-sync-recovery/` at the root
of the destination tree. Each recovery directory contains the old file and its
original relative path. A file changed during replacement can also appear there. Remove old recovery copies when you no longer need them.
The synchronizer ignores its recovery and temporary files.

### Registry logins

- `login`, `logout` and `search` run on the Mac. Logins stay in the Mac's Docker config
  and its keychain (`credsStore: "osxkeychain"`).
- The `osxkeychain` helper uses the current macOS account's login keychain when
  `HOME` points to another directory. `DOCKER_CONFIG` still selects the Docker configuration.
- `pull`, `push`, `run` and `create` take the Mac's login for the image's registry to the
  VM with the command. It stays in memory there: nothing is written to the VM's disk.
- `build` takes the Mac's logins for the registries its Dockerfile pulls from, in the same
  way. A Dockerfile on stdin takes no login.
- `run` and `create` of Docker Hub's official images (like `alpine`) take no login, so they
  need no credential helper and start quickly.
- The docker CLI sends its own logins, as with Docker.

### Resources

- The default CPU count is half of the Mac's logical CPUs, rounded down, with a minimum
  of 1 and a maximum of 16. The default memory is a quarter of the Mac's memory, rounded
  down to 256 MiB steps, with a minimum of 1 GiB and a maximum of 16 GiB. The defaults
  also respect the Mac's memory limit below and the upper limits of Apple's virtualization
  framework. For example, a Mac with 10 logical CPUs and 24 GiB gets 5 CPUs and 6 GiB.
  Idle power-off: 60 seconds.
- `podbag vm set` changes them and saves them in `~/.podbag/vm.json`:

```sh
podbag vm set --cpus 4 --memory 6G --idle 5m
podbag vm set --memory 4096M --restart     # apply now
```

- `--cpus`: from 1 to the Mac's CPUs.
- `--memory`: from 1 GiB to the Mac's memory minus 4 GiB, which macOS keeps for itself.
  On a 24 GiB Mac that is 20 GiB. A plain number is MiB. A small Mac always allows 1 GiB.
- `--idle`: `90s`, `5m`, `1h`, or `0` (never power off by itself).
- The VM uses new settings at its next start. `--restart`, or `podbag vm restart`, applies
  them now.
- A restart powers the VM off, so running containers stop. Both commands ask first. Without
  a terminal they need `--yes`.
- `PODBAG_VM_CPUS`, `PODBAG_VM_MEMORY` (MiB) and `PODBAG_VM_IDLE` (seconds) still win over
  the saved values. `vm set` says so when one is set.
- `podbag vm status --json` is for apps. It has the state (`running`, `standby` for the
  sleep mode, `starting`, `stopped`), the settings in use and those of the next start,
  this Mac's limits, the uptime, the disk use and, while the VM runs, the running
  containers, the VM's CPU and memory use and [its network](#the-vms-network). It reads
  files only, so it wakes no VM.
- The disk use is what the sparse disk takes on the Mac (`allocatedBytes`), and its size
  (64 GiB).
- `podbag vm resources [CPUS MEMORY_MIB]` reads or updates the same CPU and memory
  settings. Older homes with `vm-resources.json` are read on the next start.
- Containers get 1048576 open files and `vm.max_map_count` 262144, as in Docker Desktop.
- A container that needs more memory than the VM has is stopped with exit code 137. The VM
  keeps running.

### The VM's network

- The VM uses the network macOS shares between its VMs. Its first subnet is
  `192.168.64.0/24`.
- When that subnet is also a network of the Mac, the VM cannot reach the internet. The Mac
  sends the answers for the VM out of its own interface. Name lookups still work, and a
  pull fails with `cannot reach registry`.
- This happens when the Mac is a VM itself and its host uses the same subnet, or when its
  Wi-Fi or VPN does.
- On macOS 26 or later, podbag looks at the Mac's routes before it starts the VM. When the
  Mac has the shared subnet already, the VM gets a network of its own on the first free
  `192.168.N.0/24`. `~/.podbag/run/host.log` names it.
- macOS 15 chooses a free subnet for the shared network itself.
- podbag also looks after the start, and every 20 seconds while the VM runs. A conflict
  shows in `podbag vm start`, in `podbag check` (`VM network`), in
  `podbag vm status --json` (`networkConflict`) and after a command that cannot reach
  its registry. `podbag vm restart` ends it.
- `PODBAG_VM_SUBNET=192.168.80.0/24` chooses the VM's subnet (macOS 26 or later).
  `PODBAG_VM_SUBNET=shared` keeps the shared network.

### docker CLI, Compose and buildx

```sh
podbag system docker use        # or: export DOCKER_HOST=unix://$HOME/.podbag/run/docker.sock
docker run --rm alpine echo hi
docker compose up -d
docker buildx create --use --driver docker-container
docker buildx build --load -t app .
```

- The socket stays while the VM is off. The standby process waits on it, and the first
  request starts the VM.
- Bind mounts must come from the [active shared folders](#file-sharing).

### Ports, disk and memory

- Published ports (`-p 8080:80`) answer on the Mac's `localhost:8080`.
- UDP ports (`-p 5353:53/udp`) work too. Each client gets its own replies.
- A UDP client that sends nothing and gets nothing for 90 seconds is forgotten, as with
  Docker. Its next datagram starts again.
- If another program on the Mac has the port, podbag cannot forward it. It writes why in
  `~/.podbag/run/host.log`, and tries again every second.
- Disk space comes back while the VM runs: the Mac gets back what deleted images,
  containers and volumes used, within seconds.
- Memory comes back when the VM powers off.
- Disk writes are synced with fsync, as lima does. A power cut can lose what the drive's
  cache held.

### Build it yourself

- Release files carry the VM already. To build one: [build.md](build.md#macos).
- Use `linux/arm64` images. The VM does not provide Rosetta.

## Windows (experimental)

- On Windows 10 or 11 (x86_64 or arm64), `podbag.exe` runs its Linux engine in a WSL 2
  distribution of its own, named `podbag`.
- It is built and tested in CI, but not yet tried on a Windows machine. Please report what
  you find.

### Setup

- Turn WSL 2 on: run `wsl --install` in an administrator terminal, then restart.
- The first command imports the distribution into `%LOCALAPPDATA%\podbag\wsl`, with the
  engine that `podbag.exe` carries.
- A newer `podbag.exe` updates the engine there. Images, containers and volumes stay.
- After upgrading from a version without the drive-mount helper, run
  `podbag vm restart` if the Windows drives are still missing. This stops its containers
  and lets WSL mount the drives with the new helper.

### How it works

- Commands run in the distribution with `wsl.exe --exec`, as root, in the current folder.
- Their output, input and exit code are those of the Windows command.
- Windows paths in `-v`, `--rootfs`, `load -i` and `save -o` become WSL paths:
  `C:\src` is `/mnt/c/src`.
- Network paths (`\\server\share`) are refused.
- Named volumes and images live in the distribution.
- `podbag vm status|start|stop|restart|rm` shows, starts, stops, restarts or removes the
  distribution. `vm rm` deletes its images, containers and volumes. A stop or a restart
  stops its containers.
- `podbag vm status --json` gives the state, for apps.
- After 60 seconds without a Podbag command, the `podbag` distribution enters `standby`
  once its work has finished. The next engine command starts it again. Set
  `PODBAG_VM_IDLE` in seconds (`0` disables sleep). Desktop and TUI can watch during
  idle time. Other WSL distributions keep running.
- Podbag keeps its WSL connection open while the engine is awake, allowing detached
  containers to continue running between CLI commands.
- WSL's CPUs and memory are set for all distributions at once, in
  `%UserProfile%\.wslconfig`. podbag does not change them, so there is no `vm set` on
  Windows.
- `login`, `logout` and `search` run on Windows. Logins stay in the Windows user's Docker
  config and its credential helper.
- `pull`, `push`, `run` and `create` take the login for the image's registry to the engine
  through `WSLENV`, in memory. Nothing is written to the distribution's disk.
- `build` takes the logins for the registries its Dockerfile pulls from, in the same way.
  A Dockerfile on stdin takes no login.

### Limits

- The distribution shares WSL's network with your other WSL distributions. They see
  podbag's bridge (`podbag0`, `10.77.0.0/16`) and its firewall rules.
- Published ports reach Windows through WSL's localhost forwarding.
- Resource limits need cgroup v2. Where WSL's kernel does not have it, containers run
  without limits, with a warning.
- Not yet: the Docker API for Windows programs (the docker CLI on Windows).

## Update podbag

```sh
podbag upgrade --check          # only say whether a newer release exists
podbag upgrade                  # install the latest release (it asks first)
podbag upgrade --version 0.1.0  # install this release; the only way to go back
```

- `--yes` skips the question. Without a terminal, `upgrade` needs it.
- `--check --json` reports the CLI's `current` version, the release's `latest` version and
  whether either component has a `newer` release. When Desktop is installed, `desktop`
  gives its current version.

### How it works

- It reads the latest release from GitHub's API, over HTTPS only.
- For a standalone CLI, it downloads this system's file and the release's `SHA256SUMS` next to podbag.
- The file must match its SHA-256 sum. Nothing downloaded runs before that.
- Then the new file must print the expected version (`podbag --version`). On macOS, it
  must also have a valid signature with the virtualization entitlement.
- Only then is it renamed over podbag. The old one stays as `podbag.old`.
- On Windows a running `.exe` cannot be overwritten, so it is renamed first.
- It never goes to an older release unless `--version` asks for it.

### Where podbag is installed

- `install.sh` puts podbag in `/usr/local/bin`. Writing there needs root, so run
  `sudo podbag upgrade`. podbag says so, with the exact command (exit code 77).
- On Windows, use an administrator terminal when podbag is in a protected folder.
- On Android ARM64, `podbag upgrade` updates the CLI using the Android release binary.
- `podbag upgrade` also updates an installed Podbag Desktop release package. A separate
  CLI and Desktop are checked independently. If one already has the target version, only
  the other is downloaded. A CLI-only installation stays CLI-only.
- When the terminal command comes from Desktop, updating the package also replaces its
  bundled CLI. This works through the symlink installed on macOS and Linux.
- Desktop packages are checked against the same release's `SHA256SUMS`. On Linux the
  command runs the package manager with `sudo` when needed.
- On macOS the CLI finds Podbag in Applications, including a renamed app. For a custom
  installation, set `PODBAG_APP_DIR` to the directory containing the bundle, as with
  `install.sh`. The CLI verifies the download and replaces the app in its existing location.
- On Windows the CLI finds the installed MSI even in a custom folder. Windows on Arm
  receives the ARM64 release, including when upgrading from an emulated x64 CLI.
  A bundled Windows CLI starts
  the installer after the command exits. Windows Installer supports in-place upgrades
  to newer versions.
- If the CLI update succeeds and the Desktop installation fails, repeat the original
  `podbag upgrade` command, including `--version` if you specified it. This retries
  the Desktop update for the same release. Reopen Desktop to use the updated app.

### After the update

- macOS: the VM's guest is in the program, so the VM must restart to use the new one.
  `upgrade` restarts it at once when no container runs. Otherwise it says so: run
  `podbag vm restart` (the containers stop), or wait until the VM powers off when idle.
- Linux: a `podbag system service` that started on demand ends when its active requests
  finish, and the next command starts the new one. A service with `--timeout 0` stays.
  Running containers keep running, with their keeper.
- Each build of podbag has its own keeper (`keeper-<build>.sock`). So after an update, the
  new program starts its own keeper at once, and starts stay fast. The old keeper watches
  its containers until they end, then exits.
- Windows: the next command brings the new engine into podbag's WSL distribution.

### Limits

- The download is checked against the release's `SHA256SUMS`, which comes from the same
  place. A signature with a release key is not checked yet.

## NixOS

Add Podbag to your system flake on x86-64 or ARM64:

```nix
inputs.podbag.url = "github:SteelCrab/podbag";
```

Include `podbag` in your flake's `outputs` arguments. Add the module and settings
to the `modules` list of your existing `nixpkgs.lib.nixosSystem` configuration:

```nix
modules = [
  podbag.nixosModules.default
  {
    programs.podbag.enable = true;
    programs.podbag.desktop.enable = true; # Optional
  }
];
```

Apply the configuration with `sudo nixos-rebuild switch --flake .#HOSTNAME`,
using your configuration's name. The module installs the CLI, shell completions,
rootless networking tools, and optionally Podbag Desktop. NixOS normal users
receive subordinate IDs by default. To try it from your login session:

```sh
podbag --version
podbag run --rm --network none alpine echo hello
```

For updates, run `nix flake update podbag` in your configuration directory and
repeat the rebuild. To run the packaged CLI on its own, use
`nix run github:SteelCrab/podbag -- --version`.

## Requirements on Linux

- Linux 5.12 or later, with cgroup v2 at `/sys/fs/cgroup`.
- composefs (as root) needs Linux 6.5 or later with EROFS. Older kernels use hard-link
  trees.
- Without root:
  - `newuidmap` and `newgidmap` (package `uidmap`), with entries in `/etc/subuid` and
    `/etc/subgid`,
  - `pasta` (package `passt`) for bridge networks, or `--network host` or `none`,
  - on Ubuntu 24.04 and later, an AppArmor profile (below),
  - a systemd user session, for resource limits and the memory budget. Without it,
    containers still run, with a warning, but `--memory`, `--cpus` and `--pids-limit` are
    refused.

## AppArmor

- Ubuntu 24.04 and later set `kernel.apparmor_restrict_unprivileged_userns=1`.
- With this setting, a program without an AppArmor profile cannot make the user namespaces
  that rootless containers need.
- podbag then stops with "cannot create an unprivileged user namespace".
- Add a profile once:

  ```sh
  podbag check --apparmor-profile | sudo tee /etc/apparmor.d/podbag >/dev/null
  sudo apparmor_parser -r /etc/apparmor.d/podbag
  ```

- `podbag check --apparmor-profile` fills in podbag's path. If you move podbag, add the
  profile again.
- The [install script](../install.sh) does this for you.
- After this, podbag runs without sudo.
