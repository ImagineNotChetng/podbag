//! Podbag Desktop updates itself. It downloads its package from a release, checks it
//! against the release's `SHA256SUMS` and installs it the way the package came:
//!
//! - macOS: the new `podbag.app` is unpacked next to the old one. Its version and its
//!   signature are checked. Then it is renamed into the old one's place.
//! - Linux: `pkexec apt-get install` with the .deb, or `pkexec dnf install` with the .rpm.
//! - Windows: `msiexec` with the .msi, after the app has ended.
//!
//! Then the app starts again. The package carries the app's own `podbag`, so both change
//! together.

use crate::upgrade::{self, Package, Release, Version};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(target_os = "macos")]
const MAC_BUNDLE_ID: &str = "io.github.steelcrab.podbag";

/// Locate the Desktop executable used by the CLI and TUI.
pub fn desktop_binary(exe: &Path) -> Option<PathBuf> {
    find_desktop(exe, |path| Some(path.to_owned()))
}

fn find_desktop<T>(exe: &Path, select: impl Fn(&Path) -> Option<T>) -> Option<T> {
    let candidate = |path: PathBuf| path.is_file().then(|| select(&path)).flatten();
    if let Some(path) = std::env::var_os("PODBAG_DESKTOP_BIN") {
        return candidate(path.into());
    }
    let name = if cfg!(windows) {
        "podbag-desktop.exe"
    } else {
        "podbag-desktop"
    };
    let mut paths = vec![exe.with_file_name(name)];
    #[cfg(target_os = "macos")]
    {
        // Match install.sh: an explicit application directory selects that installation.
        if let Some(dir) = std::env::var_os("PODBAG_APP_DIR").filter(|d| !d.is_empty()) {
            return mac_desktops_in(Path::new(&dir))
                .into_iter()
                .find_map(candidate);
        }
        paths.extend(mac_desktops_in(Path::new("/Applications")));
        if let Some(home) = std::env::var_os("HOME") {
            paths.extend(mac_desktops_in(&PathBuf::from(home).join("Applications")));
        }
    }
    #[cfg(windows)]
    if let Some(dir) = windows::install_dir() {
        paths.push(dir.join(name));
    }
    #[cfg(windows)]
    for dir in [
        "LOCALAPPDATA",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
    ]
    .into_iter()
    .filter_map(std::env::var_os)
    .map(PathBuf::from)
    {
        for product in ["Podbag Desktop", "podbag"] {
            paths.push(dir.join(product).join(name));
            paths.push(dir.join("Programs").join(product).join(name));
        }
    }
    paths.extend(crate::client::choice::find_tool("podbag-desktop"));
    paths.into_iter().find_map(candidate)
}

#[cfg(target_os = "macos")]
fn mac_desktops_in(dir: &Path) -> Vec<PathBuf> {
    let executable = Path::new("Contents/MacOS/podbag-desktop");
    let mut paths = vec![dir.join("podbag.app").join(executable)];
    // Finder allows renaming an installed bundle. Try the standard name first.
    if let Ok(entries) = std::fs::read_dir(dir) {
        paths.extend(
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
                })
                .map(|app| app.join(executable)),
        );
    }
    paths
}

/// How this app was installed, so how it updates itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installer {
    /// macOS: this `.app` bundle, from the release's .zip.
    MacApp(PathBuf),
    /// Linux: the .deb (dpkg knows the package).
    Deb,
    /// Linux: the .rpm (rpm knows the package).
    Rpm,
    /// Windows: the .msi.
    Msi,
}

impl Installer {
    /// The installer of the app at `exe` (links resolved). None when the app did not come
    /// from a package (a build of its own), or when no package system knows it.
    pub fn detect(exe: &Path) -> Option<Installer> {
        match upgrade::package_of(exe)? {
            Package::MacApp(app) => Some(Installer::MacApp(app)),
            Package::Windows => Some(Installer::Msi),
            Package::Linux => linux_package().map(|(installer, _)| installer),
        }
    }

    /// The name the window gets: `macos-app`, `deb`, `rpm` or `msi`.
    pub fn name(&self) -> &'static str {
        match self {
            Installer::MacApp(_) => "macos-app",
            Installer::Deb => "deb",
            Installer::Rpm => "rpm",
            Installer::Msi => "msi",
        }
    }
}

/// Only installed packages count. dpkg also lists packages with just config files left.
fn linux_package() -> Option<(Installer, String)> {
    let query = |cmd: &str, args: &[&str]| {
        let out = Command::new(cmd).args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    if let Some(deb) = query(
        "dpkg-query",
        &["-W", "-f=${Status}\n${Version}", "podbag-desktop"],
    ) && let Some((status, version)) = deb.split_once('\n')
        && status.ends_with("ok installed")
    {
        // Debian adds an optional epoch and a packaging revision to the upstream version.
        let version = version.split_once(':').map_or(version, |(_, v)| v);
        let version = version.rsplit_once('-').map_or(version, |(v, _)| v);
        return Some((Installer::Deb, version.to_owned()));
    }
    query("rpm", &["-q", "--qf", "%{VERSION}", "podbag-desktop"]).map(|v| (Installer::Rpm, v))
}

/// The installed release package and its version, independently of the invoking CLI.
pub(super) fn installed(_cli: &Path) -> Result<Option<(Installer, Version)>, String> {
    #[cfg(target_os = "linux")]
    let found = linux_package();
    #[cfg(windows)]
    let found = windows::product_version()?.map(|v| (Installer::Msi, v));
    #[cfg(target_os = "macos")]
    let found = {
        let bundle = |exe: &Path| {
            let Package::MacApp(app) = upgrade::package_of(&exe.canonicalize().ok()?)? else {
                return None;
            };
            let id = mac_property(&app, "CFBundleIdentifier")?;
            (id == MAC_BUNDLE_ID).then_some(app)
        };
        // A bundled CLI must update its own app even when another copy is installed.
        let app = if upgrade::package_of(_cli).is_some() {
            bundle(_cli)
        } else {
            find_desktop(_cli, bundle)
        };
        match app {
            Some(app) => {
                let v =
                    mac_version(&app).ok_or("cannot read the installed Podbag Desktop version")?;
                Some((Installer::MacApp(app), v))
            }
            None => None,
        }
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let found: Option<(Installer, String)> = None;

    found
        .map(|(installer, text)| {
            Version::parse(&text)
                .map(|v| (installer, v))
                .ok_or_else(|| format!("invalid installed Podbag Desktop version {text:?}"))
        })
        .transpose()
}

#[cfg(target_os = "macos")]
pub fn mac_version(app: &Path) -> Option<String> {
    mac_property(app, "CFBundleShortVersionString")
}

#[cfg(target_os = "macos")]
fn mac_property(app: &Path, key: &str) -> Option<String> {
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The release file with the desktop package for `installer` on CPU `arch` (Rust's
/// names: `x86_64`, `aarch64`).
pub fn package_asset(installer: &Installer, arch: &str, release: &Release) -> Option<String> {
    let v = &release.version;
    let find = |prefix: String, suffix: String| {
        release
            .assets
            .iter()
            .map(|(n, _)| n)
            .find(|n| n.starts_with(&prefix) && n.ends_with(&suffix))
            .cloned()
    };
    let name = match (installer, arch) {
        (Installer::MacApp(_), "aarch64") => Some("podbag-desktop-aarch64-macos.zip".into()),
        (Installer::Msi, "x86_64" | "aarch64") => {
            Some(format!("podbag-desktop-{arch}-windows.msi"))
        }
        // podbag-desktop_0.3.0-1_amd64.deb
        (Installer::Deb, "x86_64") => find(format!("podbag-desktop_{v}-"), "_amd64.deb".into()),
        (Installer::Deb, "aarch64") => find(format!("podbag-desktop_{v}-"), "_arm64.deb".into()),
        // podbag-desktop-0.3.0-1.x86_64.rpm
        (Installer::Rpm, "x86_64" | "aarch64") => {
            find(format!("podbag-desktop-{v}-"), format!(".{arch}.rpm"))
        }
        _ => None,
    };
    name.filter(|n| release.asset(n).is_some())
}

/// What starts the new app once this one has ended (on Windows: the installer first).
#[derive(Debug)]
pub struct Restart {
    command: Command,
    #[cfg(windows)]
    download: tempfile::TempDir,
}

impl Restart {
    /// Run `program` with `args` once this process has ended.
    #[cfg(unix)]
    fn after_exit(program: &Path, args: &[&Path]) -> Restart {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(
                "pid=$1; shift; while kill -0 \"$pid\" 2>/dev/null; do sleep 0.2; done; \
                 exec \"$@\"",
            )
            .arg("sh")
            .arg(std::process::id().to_string())
            .arg(program)
            .args(args);
        Restart { command: cmd }
    }

    /// The command line, for tests and messages.
    pub fn argv(&self) -> Vec<OsString> {
        std::iter::once(self.command.get_program().to_os_string())
            .chain(self.command.get_args().map(|a| a.to_os_string()))
            .collect()
    }

    /// Start it, apart from this process: it outlives the app.
    pub fn spawn(mut self) -> Result<(), String> {
        self.command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            self.command.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW
            self.command.creation_flags(0x0800_0000);
        }
        self.command
            .spawn()
            .map_err(|e| format!("cannot start the update helper: {e}"))?;
        // The running installer helper now owns the download and removes it on exit.
        #[cfg(windows)]
        let _ = self.download.keep();
        Ok(())
    }
}

/// Download and install the package of release `wanted` (None: the latest). `current` is
/// this app's version: a release that is not newer is refused unless asked for by
/// version. Afterwards the app must end; [`Restart::spawn`] first.
pub fn install(
    installer: &Installer,
    wanted: Option<&Version>,
    current: &Version,
) -> Result<Restart, String> {
    let app = std::env::current_exe().map_err(|e| format!("cannot find this app: {e}"))?;
    install_for(installer, wanted, current, &app)
}

/// Install on behalf of the Desktop executable and restart it after this process exits.
pub fn install_for(
    installer: &Installer,
    wanted: Option<&Version>,
    current: &Version,
    _desktop_exe: &Path,
) -> Result<Restart, String> {
    let release = upgrade::fetch_release(wanted)?;
    let to = &release.version;
    if wanted.is_none() && to <= current {
        return Err(format!("Podbag Desktop {current} is up to date."));
    }
    if to == current {
        return Err(format!("Podbag Desktop {current} is already installed."));
    }
    let asset = package_asset(installer, upgrade::this_cpu(), &release)
        .ok_or_else(|| format!("release v{to} has no Podbag Desktop package for this system"))?;
    match installer {
        #[cfg(target_os = "macos")]
        Installer::MacApp(app) => {
            mac::install(app, &release, &asset)?;
            Ok(Restart::after_exit(Path::new("/usr/bin/open"), &[app]))
        }
        #[cfg(target_os = "linux")]
        Installer::Deb | Installer::Rpm => {
            linux::install(installer, &release, &asset, true, to < current)?;
            Ok(Restart::after_exit(
                Path::new("/usr/lib/podbag-desktop/podbag-desktop"),
                &[],
            ))
        }
        #[cfg(windows)]
        Installer::Msi => windows::after_exit(&release, &asset, Some(_desktop_exe)),
        #[allow(unreachable_patterns)]
        _ => Err("this package does not belong to this system".into()),
    }
}

/// Install from the terminal without starting a graphical session. A running bundled
/// Windows CLI has to exit before Windows Installer can replace it.
pub(super) fn install_from_cli(
    installer: &Installer,
    release: &Release,
    asset: &str,
    _current: &Version,
    _bundled: bool,
) -> Result<(), String> {
    match installer {
        #[cfg(target_os = "macos")]
        Installer::MacApp(app) => mac::install(app, release, asset),
        #[cfg(target_os = "linux")]
        Installer::Deb | Installer::Rpm => linux::install(
            installer,
            release,
            asset,
            false,
            release.version < *_current,
        ),
        #[cfg(windows)]
        Installer::Msi if release.version < *_current => {
            Err("Windows Installer cannot downgrade Podbag Desktop in place.".into())
        }
        #[cfg(windows)]
        Installer::Msi if _bundled => windows::after_exit(release, asset, None)?.spawn(),
        #[cfg(windows)]
        Installer::Msi => windows::install_now(release, asset),
        #[allow(unreachable_patterns)]
        _ => Err("this package does not belong to this system".into()),
    }
}

/// Whether an error means "not allowed to write here".
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn denied(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied
        || e.kind() == std::io::ErrorKind::ReadOnlyFilesystem
}

/// The new `podbag.app` must start the app, say `version` and carry a valid signature.
#[cfg(target_os = "macos")]
pub fn check_mac_app(app: &Path, version: &Version) -> Result<(), String> {
    if !app.join("Contents/MacOS/podbag-desktop").is_file() {
        return Err(format!("{} has no podbag-desktop", app.display()));
    }
    if mac_property(app, "CFBundleIdentifier").as_deref() != Some(MAC_BUNDLE_ID) {
        return Err("the downloaded app has a different bundle identifier".into());
    }
    let said = mac_version(app).unwrap_or_default();
    if Version::parse(&said).as_ref() != Some(version) {
        return Err(format!(
            "the downloaded app says version {said:?}, not {version:?}: nothing was changed",
            version = version.to_string()
        ));
    }
    let verify = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(app)
        .output()
        .map_err(|e| format!("cannot run codesign: {e}"))?;
    if !verify.status.success() {
        return Err(format!(
            "the downloaded app's signature is not valid ({}): nothing was changed",
            String::from_utf8_lossy(&verify.stderr).trim()
        ));
    }
    Ok(())
}

/// Put `new_app` in `app`'s place; the old bundle moves to `old`. When the second rename
/// fails, the old bundle goes back.
pub fn swap_app(app: &Path, new_app: &Path, old: &Path) -> Result<(), String> {
    std::fs::rename(app, old).map_err(|e| format!("cannot move {}: {e}", app.display()))?;
    if let Err(e) = std::fs::rename(new_app, app) {
        let _ = std::fs::rename(old, app);
        return Err(format!("cannot put the new app at {}: {e}", app.display()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;

    pub fn install(app: &Path, release: &Release, asset: &str) -> Result<(), String> {
        let parent = app.parent().ok_or("the app has no folder")?;
        // Next to the app: the same disk, so the bundles are renamed, not copied.
        let stage = tempfile::Builder::new()
            .prefix(".podbag-update-")
            .tempdir_in(parent)
            .map_err(|e| {
                if denied(&e) {
                    format!(
                        "cannot write to {}: move podbag.app to a folder you can write to, \
                         or install the new version from the releases page",
                        parent.display()
                    )
                } else {
                    format!("{}: {e}", parent.display())
                }
            })?;
        let zip = stage.path().join(asset);
        upgrade::download_checked(release, asset, &zip)?;
        let unpacked = stage.path().join("new");
        let out = Command::new("ditto")
            .args(["-x", "-k"])
            .arg(&zip)
            .arg(&unpacked)
            .output()
            .map_err(|e| format!("cannot run ditto: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "cannot unpack {asset}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let new_app = unpacked.join("podbag.app");
        check_mac_app(&new_app, &release.version)?;
        if app.join("Contents/MacOS/podbag").is_file() {
            upgrade::check_runs(&new_app.join("Contents/MacOS/podbag"), &release.version)?;
        }
        swap_app(app, &new_app, &stage.path().join("old.app"))?;
        // The old bundle and the .zip go with `stage`.
        Ok(())
    }
}

/// The command that installs a Linux package with administrator rights.
pub fn linux_install_command(installer: &Installer, file: &Path, dnf: bool) -> Vec<OsString> {
    let mut argv = vec!["pkexec".into()];
    argv.extend(package_command(installer, file, dnf, false));
    argv
}

fn package_command(
    installer: &Installer,
    file: &Path,
    dnf: bool,
    downgrade: bool,
) -> Vec<OsString> {
    let mut argv: Vec<OsString> = match installer {
        Installer::Deb => vec!["apt-get", "install", "-y"],
        _ if dnf => vec!["dnf", if downgrade { "downgrade" } else { "install" }, "-y"],
        _ => vec!["rpm", "-U"],
    }
    .into_iter()
    .map(OsString::from)
    .collect();
    if downgrade && *installer == Installer::Deb {
        argv.push("--allow-downgrades".into());
    } else if downgrade && !dnf && *installer == Installer::Rpm {
        argv.push("--oldpackage".into());
    }
    argv.push(file.as_os_str().to_os_string());
    argv
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    fn found(name: &str) -> bool {
        std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .chain(["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from))
            .any(|d| d.join(name).is_file())
    }

    pub fn install(
        installer: &Installer,
        release: &Release,
        asset: &str,
        graphical: bool,
        downgrade: bool,
    ) -> Result<(), String> {
        use std::os::unix::fs::PermissionsExt;
        if graphical && !found("pkexec") {
            return Err(
                "pkexec is missing, so the app cannot ask for the administrator password: \
                 install the new package from the releases page"
                    .into(),
            );
        }
        let dir = tempfile::Builder::new()
            .prefix("podbag-desktop-update-")
            .tempdir()
            .map_err(|e| format!("cannot make a folder for the download: {e}"))?;
        let file = dir.path().join(asset);
        upgrade::download_checked(release, asset, &file)?;
        // apt reads the file as its own user too.
        let _ = std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755));
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644));
        let argv = package_command(installer, &file, found("dnf"), downgrade);
        if !graphical {
            // SAFETY: geteuid has no preconditions.
            let mut cmd = if unsafe { libc::geteuid() } == 0 {
                Command::new(&argv[0])
            } else {
                let mut sudo = Command::new("sudo");
                sudo.arg(&argv[0]);
                sudo
            };
            let status = cmd
                .args(&argv[1..])
                .status()
                .map_err(|e| format!("cannot run the package installer: {e}"))?;
            return if status.success() {
                Ok(())
            } else {
                Err(format!(
                    "the Podbag Desktop package installer ended with {status}"
                ))
            };
        }
        let out = Command::new("pkexec")
            .args(&argv)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run pkexec: {e}"))?;
        match out.status.code() {
            Some(0) => {}
            Some(126) => {
                return Err("the administrator password was not given: nothing was changed".into());
            }
            Some(127) => {
                return Err(
                    "pkexec could not ask for the administrator password: nothing was changed"
                        .into(),
                );
            }
            _ => {
                let text = String::from_utf8_lossy(&out.stderr);
                let tail: Vec<&str> = text.lines().rev().take(5).collect();
                let tail: Vec<&str> = tail.into_iter().rev().collect();
                return Err(format!(
                    "the package was not installed:\n{}",
                    tail.join("\n")
                ));
            }
        }
        Ok(())
    }
}

/// The PowerShell script that waits for the app (`pid`) to end, runs the installer and
/// starts the new app. Paths are quoted for PowerShell; the .msi path also for msiexec.
pub fn windows_script(pid: u32, msi: &Path, exe: &Path, dir: &Path) -> String {
    windows_install_script(pid, msi, Some(exe), dir)
}

fn windows_install_script(pid: u32, msi: &Path, restart: Option<&Path>, dir: &Path) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let msi = q(&format!("\"{}\"", msi.display()));
    let restart = restart.map(|exe| format!(
        "if ($p.ExitCode -eq 0 -or $p.ExitCode -eq 3010) {{ Start-Process -FilePath {} }}; ",
        q(&exe.display().to_string())
    )).unwrap_or_default();
    let dir = q(&dir.display().to_string());
    format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; \
         $p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList @('/i', {msi}, '/passive', '/norestart'); \
         {restart}Remove-Item -LiteralPath {dir} -Recurse -Force -ErrorAction SilentlyContinue"
    )
}

#[cfg(windows)]
pub(super) mod windows {
    use super::*;
    use windows_sys::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
        INSTALLPROPERTY_INSTALLLOCATION, INSTALLPROPERTY_VERSIONSTRING, INSTALLSTATE_DEFAULT,
        INSTALLSTATE_LOCAL, MsiEnumRelatedProductsW, MsiGetComponentPathW, MsiGetProductInfoW,
        MsiQueryProductStateW,
    };

    // The UpgradeCode shared by the WiX and earlier Tauri packages.
    const UPGRADE_CODE: windows_sys::core::PCWSTR =
        windows_sys::core::w!("{43294F5F-5CA2-5C9B-AD98-D421422A0586}");

    fn installed_product() -> Result<Option<[u16; 39]>, String> {
        let mut product = [0u16; 39]; // GUID with braces and terminating NUL
        let mut index = 0;
        loop {
            // SAFETY: the input is terminated and the output holds a complete product code.
            match unsafe { MsiEnumRelatedProductsW(UPGRADE_CODE, 0, index, product.as_mut_ptr()) } {
                ERROR_NO_MORE_ITEMS => return Ok(None),
                ERROR_SUCCESS => {
                    // Advertised products also appear in the list. Only update installed ones.
                    // SAFETY: MSI wrote a terminated GUID to product.
                    if unsafe { MsiQueryProductStateW(product.as_ptr()) } == INSTALLSTATE_DEFAULT {
                        return Ok(Some(product));
                    }
                }
                code => {
                    return Err(format!(
                        "Windows Installer could not list Podbag Desktop ({code})"
                    ));
                }
            }
            index += 1;
        }
    }

    fn product_property(
        product: &[u16; 39],
        property: windows_sys::core::PCWSTR,
    ) -> Result<String, String> {
        let mut buf = vec![0u16; 32768]; // also fits an extended Windows path
        let mut len = buf.len() as u32;
        // SAFETY: both inputs are terminated and len is the writable buffer size in WCHARs.
        let code =
            unsafe { MsiGetProductInfoW(product.as_ptr(), property, buf.as_mut_ptr(), &mut len) };
        if code != ERROR_SUCCESS {
            return Err(format!(
                "Windows Installer could not read the Podbag Desktop package ({code})"
            ));
        }
        Ok(String::from_utf16_lossy(&buf[..len as usize]))
    }

    pub(super) fn product_version() -> Result<Option<String>, String> {
        installed_product()?
            .map(|p| product_property(&p, INSTALLPROPERTY_VERSIONSTRING))
            .transpose()
    }

    pub(in crate::upgrade) fn install_dir() -> Option<PathBuf> {
        let product = installed_product().ok()??;
        if let Ok(dir) = product_property(&product, INSTALLPROPERTY_INSTALLLOCATION)
            && !dir.is_empty()
        {
            return Some(PathBuf::from(dir));
        }
        // Older MSIs can omit InstallLocation. Both installers use the same component
        // GUID for the Desktop executable, including in a custom installation folder.
        let component = windows_sys::core::w!("{99D0054F-5D45-5BEB-8C5F-8CA3ED54325A}");
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        // SAFETY: GUIDs are terminated and len is the writable buffer size in WCHARs.
        let state = unsafe {
            MsiGetComponentPathW(product.as_ptr(), component, buf.as_mut_ptr(), &mut len)
        };
        if state != INSTALLSTATE_LOCAL {
            return None;
        }
        Path::new(&String::from_utf16_lossy(&buf[..len as usize]))
            .parent()
            .map(Path::to_owned)
    }

    fn download(release: &Release, asset: &str) -> Result<tempfile::TempDir, String> {
        let dir = tempfile::Builder::new()
            .prefix("podbag-desktop-update-")
            .tempdir()
            .map_err(|e| format!("cannot make a folder for the download: {e}"))?;
        upgrade::download_checked(release, asset, &dir.path().join(asset))?;
        Ok(dir)
    }

    pub fn install_now(release: &Release, asset: &str) -> Result<(), String> {
        let dir = download(release, asset)?;
        let status = Command::new("msiexec.exe")
            .arg("/i")
            .arg(dir.path().join(asset))
            .args(["/passive", "/norestart"])
            .status()
            .map_err(|e| format!("cannot start msiexec: {e}"))?;
        match status.code() {
            Some(0) => Ok(()),
            Some(3010) => {
                println!("Restart Windows to finish updating Podbag Desktop.");
                Ok(())
            }
            _ => Err(format!("Windows Installer ended with {status}")),
        }
    }

    pub fn after_exit(
        release: &Release,
        asset: &str,
        exe: Option<&Path>,
    ) -> Result<Restart, String> {
        let dir = download(release, asset)?;
        let msi = dir.path().join(asset);
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
        ])
        .arg(windows_install_script(
            std::process::id(),
            &msi,
            exe,
            dir.path(),
        ));
        Ok(Restart {
            command: cmd,
            download: dir,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, names: &[&str]) -> Release {
        Release {
            version: Version::parse(tag).unwrap(),
            assets: names
                .iter()
                .map(|n| (n.to_string(), format!("https://x/{n}")))
                .collect(),
        }
    }

    const NAMES: &[&str] = &[
        "SHA256SUMS",
        "podbag-aarch64-macos",
        "podbag-desktop-0.4.0-1.aarch64.rpm",
        "podbag-desktop-0.4.0-1.x86_64.rpm",
        "podbag-desktop-aarch64-macos.zip",
        "podbag-desktop-aarch64-windows.msi",
        "podbag-desktop-x86_64-windows.msi",
        "podbag-desktop_0.4.0-1_amd64.deb",
        "podbag-desktop_0.4.0-1_arm64.deb",
    ];

    #[test]
    fn each_installer_finds_its_package() {
        let r = release("v0.4.0", NAMES);
        let mac = Installer::MacApp("/Applications/podbag.app".into());
        let got = |i: &Installer, arch: &str| package_asset(i, arch, &r);
        assert_eq!(
            got(&mac, "aarch64").as_deref(),
            Some("podbag-desktop-aarch64-macos.zip")
        );
        let legacy = release("v0.4.0", &["podbag-desktop-x86_64-macos.zip"]);
        assert_eq!(package_asset(&mac, "x86_64", &legacy), None);
        assert_eq!(
            got(&Installer::Deb, "x86_64").as_deref(),
            Some("podbag-desktop_0.4.0-1_amd64.deb")
        );
        assert_eq!(
            got(&Installer::Deb, "aarch64").as_deref(),
            Some("podbag-desktop_0.4.0-1_arm64.deb")
        );
        assert_eq!(
            got(&Installer::Rpm, "x86_64").as_deref(),
            Some("podbag-desktop-0.4.0-1.x86_64.rpm")
        );
        assert_eq!(
            got(&Installer::Rpm, "aarch64").as_deref(),
            Some("podbag-desktop-0.4.0-1.aarch64.rpm")
        );
        assert_eq!(
            got(&Installer::Msi, "aarch64").as_deref(),
            Some("podbag-desktop-aarch64-windows.msi")
        );
        assert_eq!(got(&Installer::Deb, "riscv64"), None);
    }

    #[test]
    fn a_package_of_another_version_or_a_missing_one_is_not_taken() {
        // A .deb of another version in the release is not this release's package.
        let r = release("v0.4.1", NAMES);
        assert_eq!(package_asset(&Installer::Deb, "x86_64", &r), None);
        assert_eq!(package_asset(&Installer::Rpm, "x86_64", &r), None);
        let r = release("v0.4.0", &["SHA256SUMS", "podbag-aarch64-macos"]);
        let mac = Installer::MacApp("/Applications/podbag.app".into());
        assert_eq!(package_asset(&mac, "aarch64", &r), None);
        assert_eq!(package_asset(&Installer::Msi, "x86_64", &r), None);
    }

    #[test]
    fn installers_have_names() {
        let names: Vec<_> = [
            Installer::MacApp("/a.app".into()),
            Installer::Deb,
            Installer::Rpm,
            Installer::Msi,
        ]
        .iter()
        .map(Installer::name)
        .collect();
        assert_eq!(names, ["macos-app", "deb", "rpm", "msi"]);
        assert_eq!(Installer::detect(Path::new("/usr/local/bin/podbag")), None);
        assert_eq!(
            Installer::detect(Path::new(
                "/Applications/podbag.app/Contents/MacOS/podbag-desktop"
            )),
            Some(Installer::MacApp("/Applications/podbag.app".into()))
        );
    }

    #[test]
    fn linux_packages_install_with_pkexec() {
        let f = Path::new("/tmp/u/podbag-desktop_0.4.0-1_amd64.deb");
        let s = |v: Vec<OsString>| {
            v.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            s(linux_install_command(&Installer::Deb, f, true)),
            "pkexec apt-get install -y /tmp/u/podbag-desktop_0.4.0-1_amd64.deb"
        );
        let f = Path::new("/tmp/u/p.rpm");
        assert_eq!(
            s(linux_install_command(&Installer::Rpm, f, true)),
            "pkexec dnf install -y /tmp/u/p.rpm"
        );
        assert_eq!(
            s(linux_install_command(&Installer::Rpm, f, false)),
            "pkexec rpm -U /tmp/u/p.rpm"
        );
    }

    #[test]
    fn the_windows_script_quotes_paths() {
        let s = windows_script(
            42,
            Path::new(r"C:\Users\Jo O'Neil\AppData\Local\Temp\u\podbag-desktop-x86_64-windows.msi"),
            Path::new(r"C:\Program Files\Podbag Desktop\podbag-desktop.exe"),
            Path::new(r"C:\Users\Jo O'Neil\AppData\Local\Temp\u"),
        );
        assert!(s.starts_with("Wait-Process -Id 42 "), "{s}");
        assert!(
            s.contains(r#"'/i', '"C:\Users\Jo O''Neil\AppData\Local\Temp\u\podbag-desktop-x86_64-windows.msi"', '/passive'"#),
            "{s}"
        );
        assert!(
            s.contains(
                r"Start-Process -FilePath 'C:\Program Files\Podbag Desktop\podbag-desktop.exe'"
            ),
            "{s}"
        );
        assert!(
            s.contains(r"Remove-Item -LiteralPath 'C:\Users\Jo O''Neil\AppData\Local\Temp\u' "),
            "{s}"
        );
    }

    #[test]
    fn the_new_app_takes_the_old_ones_place() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("podbag.app");
        let new_app = dir.path().join("stage/new/podbag.app");
        let old = dir.path().join("stage/old.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/v"), "old").unwrap();
        std::fs::create_dir_all(new_app.join("Contents")).unwrap();
        std::fs::write(new_app.join("Contents/v"), "new").unwrap();
        swap_app(&app, &new_app, &old).unwrap();
        assert_eq!(
            std::fs::read_to_string(app.join("Contents/v")).unwrap(),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(old.join("Contents/v")).unwrap(),
            "old"
        );
        // When the new app is missing, the old one stays where it was.
        let gone = dir.path().join("stage/none.app");
        let old2 = dir.path().join("stage/old2.app");
        assert!(swap_app(&app, &gone, &old2).is_err());
        assert_eq!(
            std::fs::read_to_string(app.join("Contents/v")).unwrap(),
            "new"
        );
        assert!(!old2.exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_restart_waits_for_this_process() {
        let r = Restart::after_exit(
            Path::new("/usr/bin/open"),
            &[Path::new("/Applications/podbag.app")],
        );
        let argv: Vec<String> = r
            .argv()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv[0], "/bin/sh");
        assert_eq!(argv[3], "sh");
        assert_eq!(argv[4], std::process::id().to_string());
        assert_eq!(&argv[5..], ["/usr/bin/open", "/Applications/podbag.app"]);
    }

    /// A small signed `podbag.app` that says `version`.
    #[cfg(target_os = "macos")]
    fn fake_app(dir: &Path, version: &str) -> PathBuf {
        let app = dir.join("podbag.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::copy("/usr/bin/true", app.join("Contents/MacOS/podbag-desktop")).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>podbag-desktop</string>
  <key>CFBundleIdentifier</key><string>io.github.steelcrab.podbag</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
</dict></plist>"#
            ),
        )
        .unwrap();
        let ok = Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&app)
            .status()
            .unwrap()
            .success();
        assert!(ok, "codesign");
        app
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_downloaded_mac_app_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let app = fake_app(dir.path(), "0.4.0");
        let v = |s: &str| Version::parse(s).unwrap();
        check_mac_app(&app, &v("0.4.0")).unwrap();
        let err = check_mac_app(&app, &v("0.4.1")).unwrap_err();
        assert!(err.contains("\"0.4.0\""), "{err}");
        // A changed file breaks the signature.
        std::fs::write(app.join("Contents/MacOS/extra"), "x").unwrap();
        let err = check_mac_app(&app, &v("0.4.0")).unwrap_err();
        assert!(err.contains("signature"), "{err}");
        assert!(check_mac_app(&dir.path().join("none.app"), &v("0.4.0")).is_err());
    }
}
