//! Built-in sandbox tool discovery and command plans. The host supplies its program
//! lookup and version runner. Policy checks, probes, and the launch live in cpt.

use std::path::{Path, PathBuf};

const SEATBELT: &str = "/usr/bin/sandbox-exec";

/// A box for a command cpt runs on a person's behalf but did not write (an agent's check):
/// what it may not see, what it may see or write inside that, no network.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Confine {
    /// Closed: not read, not written (except as `read` and `write` reopen).
    pub hide: Vec<PathBuf>,
    /// Reopened for reading inside `hide`.
    pub read: Vec<PathBuf>,
    /// Reopened for reading and writing inside `hide`.
    pub write: Vec<PathBuf>,
    /// Closed whatever else says (cpt's configuration and state).
    pub private: Vec<PathBuf>,
    pub network: bool,
    /// The loopback port of the session's egress proxy: with `network` closed, the one
    /// opening that stays, so what may leave leaves through the proxy and is recorded.
    pub egress_proxy: Option<u16>,
    /// Where the command starts (a box that is another machine needs to be told).
    pub workdir: Option<PathBuf>,
    /// Writes land in `write` only: nothing else of the machine is written (no shared
    /// `/tmp`, no home), so one box leaves nothing for another to find.
    pub writes_only: bool,
}

/// Which box to use: the OS's own (sandbox-exec, bwrap), or a Linux VM (Apple's
/// `container`), which shows the command only the folders it may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxKind {
    Native,
    Container { image: String },
    Named { name: String, image: Option<String> },
}

/// The oldest `container` whose options cpt uses (`--network none`, `--cap-drop`,
/// `--read-only`): 1.7.
pub const CONTAINER_MIN: (u32, u32) = (1, 7);

/// The version in `container --version`'s answer ("container CLI version 1.7.1 (...)").
pub fn container_version(answer: &str) -> Option<(u32, u32, u32)> {
    let v = answer.split_whitespace().skip_while(|w| *w != "version").nth(1)?;
    let mut n = v.split('.').map(|p| p.parse::<u32>().ok());
    Some((n.next()??, n.next()??, n.next().flatten().unwrap_or(0)))
}

/// How the host verifies that the sandbox has closed its network.
#[derive(Clone, Copy)]
pub enum NetworkProbe {
    HostLoopback,
    GuestInterfaces,
}

type Version = (u32, u32, u32);
type BuildPlan = fn(&Path, Option<&str>, &Confine, &[String]) -> Result<Vec<String>, String>;

struct VersionCheck {
    args: &'static [&'static str],
    parse: fn(&Path, &str) -> Result<Version, String>,
}

struct Driver {
    name: &'static str,
    native_os: Option<&'static str>,
    program: &'static str,
    missing: &'static str,
    network_probe: NetworkProbe,
    egress_proxy: bool,
    host_session: bool,
    image: bool,
    version_check: Option<VersionCheck>,
    plan: BuildPlan,
}

static DRIVERS: &[Driver] = &[
    Driver {
        name: "seatbelt",
        native_os: Some("darwin"),
        program: SEATBELT,
        missing: "this Mac has no /usr/bin/sandbox-exec",
        network_probe: NetworkProbe::HostLoopback,
        egress_proxy: true,
        host_session: true,
        image: false,
        version_check: None,
        plan: |bin, _, c, inner| Ok(seatbelt_argv(bin, c, inner)),
    },
    Driver {
        name: "bubblewrap",
        native_os: Some("linux"),
        program: "bwrap",
        missing: "bwrap (bubblewrap) is not installed",
        network_probe: NetworkProbe::HostLoopback,
        egress_proxy: false,
        host_session: true,
        image: false,
        version_check: None,
        plan: |bin, _, c, inner| Ok(bwrap_argv(bin, c, inner)),
    },
    Driver {
        name: "container",
        native_os: None,
        program: "container",
        missing: "Apple's container is not installed (a person installs it with cpt tools install apple_container)",
        network_probe: NetworkProbe::GuestInterfaces,
        egress_proxy: false,
        host_session: false,
        image: true,
        version_check: Some(VersionCheck { args: &["--version"], parse: check_container_version }),
        plan: |bin, image, c, inner| {
            let image = image.filter(|image| valid_image(image)).ok_or("a container box needs image (pin it: name@sha256:...)")?;
            container_argv(bin, image, c, inner).ok_or_else(|| "a container box needs a writable folder".to_owned())
        },
    },
];

fn registered(name: &str) -> Result<&'static Driver, String> {
    DRIVERS.iter().find(|driver| driver.name == name).ok_or_else(|| format!("unknown sandbox driver {name:?}"))
}

impl BoxKind {
    /// Interpret the operator's configuration using the same registry as discovery.
    pub fn configured(name: &str, image: Option<String>) -> Result<Self, String> {
        if name == "native" && image.is_none() {
            return Ok(Self::Native);
        }
        let driver = DRIVERS.iter().find(|driver| driver.name == name).ok_or_else(|| {
            let names = DRIVERS.iter().map(|driver| driver.name).collect::<Vec<_>>().join(", ");
            format!("kind {name:?}: use native or container, or select a registered driver ({names})")
        })?;
        match (driver.image, image.as_deref()) {
            (true, Some(image)) if valid_image(image) => {}
            (true, _) => return Err(format!("a {name} box needs image (pin it: name@sha256:...)")),
            (false, Some(_)) => return Err(format!("a {name} box does not take an image")),
            (false, None) => {}
        }
        if name == "container" {
            return Ok(Self::Container { image: image.ok_or("a container box needs image")? });
        }
        Ok(Self::Named { name: name.to_owned(), image })
    }

    pub fn label(&self) -> String {
        match self {
            Self::Native => "native".into(),
            Self::Container { image } => format!("container ({image})"),
            Self::Named { name, image: Some(image) } => format!("{name} ({image})"),
            Self::Named { name, image: None } => name.clone(),
        }
    }

    /// Whether the backend shares the host process namespace with the command.
    pub fn host_session(&self) -> bool {
        match self {
            Self::Native => true,
            Self::Container { .. } => false,
            Self::Named { name, .. } => registered(name).is_ok_and(|driver| driver.host_session),
        }
    }
}

/// Identity of the resolved command plan for sharing successful host probes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    driver: &'static str,
    bin: PathBuf,
    image: Option<String>,
    version: Option<Version>,
}

/// A sandbox bound to the executable selected by discovery.
pub struct Sandbox {
    driver: &'static Driver,
    identity: Identity,
}

impl Sandbox {
    /// Resolve a configured sandbox using the host's program lookup and version runner.
    pub fn resolve(
        kind: &BoxKind,
        os: &str,
        find: impl Fn(&str) -> Option<PathBuf>,
        version_output: impl Fn(&Path, &[&str]) -> Result<String, String>,
    ) -> Result<Self, String> {
        let (driver, image) = match kind {
            BoxKind::Native => (DRIVERS.iter().find(|driver| driver.native_os == Some(os)).ok_or_else(|| format!("cpt knows no box on {os}"))?, None),
            BoxKind::Container { image } => (registered("container")?, Some(image)),
            BoxKind::Named { name, image } => (registered(name)?, image.as_ref()),
        };
        if driver.native_os.is_some_and(|required| required != os) {
            return Err(format!("{} is unavailable on {os}", driver.name));
        }
        let bin = find(driver.program).ok_or(driver.missing)?;
        let version = driver.version_check.as_ref().map(|check| (check.parse)(&bin, &version_output(&bin, check.args)?)).transpose()?;
        let identity = Identity { driver: driver.name, bin, image: image.cloned(), version };
        Ok(Self { driver, identity })
    }

    pub fn executable(&self) -> &Path {
        &self.identity.bin
    }

    pub fn name(&self) -> &str {
        self.driver.name
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Whether a confined job can access the operator's loopback proxy and close other egress.
    pub fn supports_egress_proxy(&self) -> bool {
        self.driver.egress_proxy
    }

    pub fn network_probe(&self) -> NetworkProbe {
        self.driver.network_probe
    }

    /// Render the backend-specific plan for a confinement request validated by the host.
    pub fn argv(&self, c: &Confine, inner: &[String]) -> Result<Vec<String>, String> {
        (self.driver.plan)(&self.identity.bin, self.identity.image.as_deref(), c, inner)
    }
}

fn check_container_version(bin: &Path, answer: &str) -> Result<(u32, u32, u32), String> {
    let version = container_version(answer).ok_or_else(|| format!("cannot tell the version of {} ({:?})", bin.display(), answer.trim()))?;
    let (a, b, c) = version;
    if (a, b) < CONTAINER_MIN {
        return Err(format!(
            "container {a}.{b}.{c} is older than {}.{}; a person updates it with cpt tools install apple_container",
            CONTAINER_MIN.0, CONTAINER_MIN.1
        ));
    }
    Ok(version)
}

fn valid_image(image: &str) -> bool {
    !image.trim().is_empty() && !image.starts_with('-')
}

/// Argv running `inner` in a `container` VM that sees only `c.read` (read-only) and
/// `c.write`: no network device at all (`--network none`: only loopback), no capabilities
/// (so none can be made), a read-only root with a scratch `/tmp`. Inside, the mounted
/// folders belong to root, and the command runs as that root, stripped of capabilities.
pub fn container_argv(container: &Path, image: &str, c: &Confine, inner: &[String]) -> Option<Vec<String>> {
    c.write.first()?;
    if !valid_image(image) {
        return None;
    }
    let s = |p: &Path| p.display().to_string();
    let mut v = vec![s(container), "run".into(), "--rm".into(), "--progress".into(), "none".into()];
    v.extend(["--network".into(), "none".into(), "--no-dns".into(), "--cap-drop".into(), "ALL".into()]);
    v.extend(["--read-only".into(), "--tmpfs".into(), "/tmp".into()]);
    for r in &c.read {
        v.extend(["--mount".into(), format!("type=bind,source={0},target={0},readonly", s(r))]);
    }
    for w in &c.write {
        v.extend(["--mount".into(), format!("type=bind,source={0},target={0}", s(w))]);
    }
    if let Some(d) = &c.workdir {
        v.extend(["--workdir".into(), s(d)]);
    }
    v.push(image.to_owned());
    v.extend(inner.iter().cloned());
    Some(v)
}

/// Render a native sandbox plan for a specified OS without discovering or running tools.
pub fn native_argv(os: &str, c: &Confine, inner: &[String], bwrap: Option<&Path>) -> Option<Vec<String>> {
    match os {
        "darwin" => Some(seatbelt_argv(Path::new(SEATBELT), c, inner)),
        "linux" => Some(bwrap_argv(bwrap?, c, inner)),
        _ => None,
    }
}

fn seatbelt_argv(bin: &Path, c: &Confine, inner: &[String]) -> Vec<String> {
    let q = |p: &Path| format!("{:?}", p.display().to_string());
    let mut prof = String::from("(version 1)(allow default)\n");
    if c.writes_only {
        // Later rules win: the write folders below reopen themselves.
        prof.push_str("(deny file-write* (subpath \"/\"))\n(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\"))\n");
    }
    if !c.network {
        prof.push_str("(deny network*)\n");
        if let Some(port) = c.egress_proxy {
            // Later rules win: the proxy's door is the one passage left.
            // Seatbelt names the loopback only as "localhost" ("127.0.0.1:<port>" is refused
            // when the profile is read: the box would not start at all).
            prof.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n"));
        }
    }
    for h in &c.hide {
        // The closed folder itself: its metadata, not its listing (which names what is in it).
        prof.push_str(&format!("(deny file-read* (subpath {h}))\n(allow file-read-metadata (literal {h}))\n(deny file-write* (subpath {h}))\n", h = q(h)));
    }
    for r in c.read.iter().chain(&c.write) {
        prof.push_str(&format!("(allow file-read* (subpath {}))\n", q(r)));
    }
    for w in &c.write {
        prof.push_str(&format!("(allow file-write* (subpath {}))\n", q(w)));
    }
    // The folders above a reopened place, inside a closed one: their own metadata
    // only (not their contents, not their listing), so that a program can resolve
    // the path it works in (swift will not start in a folder it cannot).
    let mut above: Vec<&Path> =
        c.read.iter().chain(&c.write).flat_map(|r| r.ancestors().skip(1)).filter(|a| c.hide.iter().any(|h| a.starts_with(h) && *a != h.as_path())).collect();
    above.sort();
    above.dedup();
    for a in above {
        prof.push_str(&format!("(allow file-read-metadata (literal {}))\n", q(a)));
    }
    for p in &c.private {
        prof.push_str(&format!("(deny file-read* file-write* (subpath {}))\n", q(p)));
    }
    let mut v = vec![bin.display().to_string(), "-p".into(), prof];
    v.extend(inner.iter().cloned());
    v
}

fn bwrap_argv(bin: &Path, c: &Confine, inner: &[String]) -> Vec<String> {
    // Later mounts cover earlier ones: the whole system, then the hidden places
    // emptied, then the reopened ones put back, then the private ones emptied.
    let s = |p: &Path| p.display().to_string();
    let whole = if c.writes_only { "--ro-bind" } else { "--bind" };
    let mut v: Vec<String> =
        vec![s(bin), "--die-with-parent".into(), whole.into(), "/".into(), "/".into(), "--dev".into(), "/dev".into(), "--proc".into(), "/proc".into()];
    if c.writes_only {
        v.extend(["--tmpfs".into(), "/tmp".into()]);
    }
    if !c.network {
        v.push("--unshare-net".into());
    }
    for h in &c.hide {
        v.extend(["--tmpfs".into(), s(h)]);
    }
    for r in &c.read {
        v.extend(["--ro-bind".into(), s(r), s(r)]);
    }
    for w in &c.write {
        v.extend(["--bind".into(), s(w), s(w)]);
    }
    for p in &c.private {
        v.extend(["--tmpfs".into(), s(p)]);
    }
    // The emptied places are closed for writing too (a tmpfs takes writes, which
    // would vanish but tell the program it may write there). Last, once every
    // mount point in them is made; bwrap's remount leaves the mounts in them as
    // they are.
    for p in c.hide.iter().chain(&c.private) {
        v.extend(["--remount-ro".into(), s(p)]);
    }
    v.push("--".into());
    v.extend(inner.iter().cloned());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_resolves_the_native_alias_and_a_named_driver() {
        let find = |name: &str| Some(Path::new("/test").join(name));
        let version = |_: &Path, _: &[&str]| panic!("native sandbox lookup must not run a version command");
        let named = BoxKind::configured("bubblewrap", None).unwrap();
        let native = Sandbox::resolve(&BoxKind::Native, "linux", find, version).unwrap();
        let linux = Sandbox::resolve(&named, "linux", find, version).unwrap();
        assert_eq!(native.identity(), linux.identity());
        assert!(named.host_session());
        assert!(!linux.supports_egress_proxy());
        assert!(matches!(linux.network_probe(), NetworkProbe::HostLoopback));
        assert!(Sandbox::resolve(&named, "darwin", find, version).is_err());
        assert!(BoxKind::configured("/tmp/custom-wrapper", None).is_err());
    }

    #[test]
    fn a_container_is_checked_before_its_plan_is_used() {
        let kind = BoxKind::configured("container", Some("alpine@sha256:abc".into())).unwrap();
        let find = |_: &str| Some(PathBuf::from("/test/container"));
        let old = Sandbox::resolve(&kind, "darwin", find, |_, args| {
            assert_eq!(args, ["--version"]);
            Ok("container CLI version 1.6.9".into())
        });
        assert!(old.err().unwrap().contains("older than 1.7"));
        let current = Sandbox::resolve(&kind, "darwin", find, |_, _| Ok("container CLI version 1.7.1".into())).unwrap();
        assert!(!kind.host_session());
        assert!(!current.supports_egress_proxy());
        assert!(matches!(current.network_probe(), NetworkProbe::GuestInterfaces));
        assert!(BoxKind::configured("container", Some("--privileged".into())).is_err());
    }
}
