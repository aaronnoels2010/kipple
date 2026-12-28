// SPDX-License-Identifier: GPL-3.0-or-later
//! What container engines on this computer (Docker Desktop, Colima, …) keep, and the part that
//! can go (ADR-0010). Asked of the `docker` tool: their disks are one file from the outside.
//! Only engines behind a local socket, never one on a server.
//!
//! There is no Trash here, so what may go is decided by rules, again right before it goes: the
//! build cache, images without a name, and volumes that are a tool's cache by their name. Docker
//! itself refuses what a container uses. Every other volume can hold a database: only counted.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

use super::command::run;
use crate::{PortError, PortResult};

const ASK: Duration = Duration::from_secs(15);
/// The engine measures every image and volume.
const MEASURE: Duration = Duration::from_secs(120);
const CLEAN: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Several {
    pub count: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub name: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Engine {
    /// The engine's own ID.
    pub id: String,
    pub name: String,
    pub build_cache: u64,
    /// Left behind by a newer build of the same name.
    pub unnamed_images: Several,
    /// Caches of package managers and compilers, that no container uses.
    pub cache_volumes: Vec<Volume>,
    /// Called "…-target", that no container uses: build output, most likely.
    pub build_volumes: Vec<Volume>,
    /// Not offered: they can hold data, or are images someone named.
    pub other_volumes: Several,
    pub unused_images: Several,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Containers {
    pub engines: Vec<Engine>,
    /// Installed, but not running: nothing to ask.
    pub stopped: Vec<String>,
}

/// What to clean of one engine. Only volumes that were shown to the user, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainerCleanup {
    pub build_cache: bool,
    pub unnamed_images: bool,
    pub volumes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContainersCleaned {
    pub bytes: u64,
    /// Something of it is still there.
    pub incomplete: bool,
}

/// The engines on this computer; empty without the `docker` tool.
pub fn containers(home: &Path) -> Containers {
    let Some(docker) = Tool::find("docker", home) else {
        return Containers::default();
    };
    let mut found = Containers::default();
    for context in contexts(&docker) {
        match docker.engine(&context) {
            Some(id) if found.engines.iter().any(|e| e.id == id) => {}
            Some(id) => match docker.measure(&context) {
                Some(mut engine) => {
                    engine.id = id;
                    found.engines.push(engine);
                }
                None => found.stopped.push(display_name(&context)),
            },
            // The plain socket is nobody's in particular.
            None if context == "default" => {}
            None => found.stopped.push(display_name(&context)),
        }
    }
    found
}

/// Cleans up the engine `id`, for good. What isn't unused and safe by the rules above any more
/// stays, and so does a volume with a name the rules don't know.
pub fn clean_containers(
    home: &Path,
    id: &str,
    what: &ContainerCleanup,
) -> PortResult<ContainersCleaned> {
    let docker = Tool::find("docker", home).ok_or(PortError::Unsupported)?;
    let context = contexts(&docker)
        .into_iter()
        .find(|c| docker.engine(c).as_deref() == Some(id))
        .ok_or(PortError::Unsupported)?;
    let now = docker.measure(&context).ok_or(PortError::Unsupported)?;
    let end = std::time::Instant::now() + CLEAN;
    let mut done = ContainersCleaned::default();
    let mut went = |ok: bool, bytes: u64| {
        if ok {
            done.bytes += bytes;
        } else {
            done.incomplete = true;
        }
    };
    if what.build_cache {
        went(docker.prune_builds(&context), now.build_cache);
    }
    for name in &what.volumes {
        let mut offered = now.cache_volumes.iter().chain(&now.build_volumes);
        let bytes = offered.find(|v| v.name == *name).map(|v| v.bytes);
        // Without force: Docker refuses one that a container uses since.
        // One end for all of them: an engine that hangs would take it each time.
        let gone = bytes.is_some()
            && std::time::Instant::now() < end
            && docker
                .ask(&context, &["volume", "rm", "--", name], MEASURE)
                .is_some();
        went(gone, bytes.unwrap_or(0));
    }
    if what.unnamed_images {
        let gone = docker.ask(&context, &["image", "prune", "-f"], CLEAN);
        went(gone.is_some(), now.unnamed_images.bytes);
    }
    give_back(home, &context);
    Ok(done)
}

/// Colima's disk only shrinks when its system says what is free; it does by itself once a week.
fn give_back(home: &Path, context: &str) {
    let profile = match context.strip_prefix("colima") {
        Some("") => "default",
        Some(rest) if rest.starts_with('-') => &rest[1..],
        _ => return,
    };
    if let Some(colima) = Tool::find("colima", home) {
        let args = [
            "ssh",
            "--profile",
            profile,
            "--",
            "sudo",
            "-n",
            "fstrim",
            "-a",
        ];
        let _ = run(colima.command().args(args), CLEAN);
    }
}

struct Tool {
    program: PathBuf,
    folders: Vec<PathBuf>,
    home: PathBuf,
}

impl Tool {
    /// Where its installers put it: an app isn't started with the PATH of a terminal.
    fn find(name: &str, home: &Path) -> Option<Self> {
        let folders: Vec<PathBuf> = if cfg!(windows) {
            std::env::var_os("ProgramFiles")
                .map(|p| Path::new(&p).join(r"Docker\Docker\resources\bin"))
                .into_iter()
                .chain([home.join(r".rd\bin")])
                .collect()
        } else {
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin",
            ]
            .iter()
            .map(PathBuf::from)
            .chain([".docker/bin", ".rd/bin", ".orbstack/bin"].map(|f| home.join(f)))
            .collect()
        };
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let program = folders
            .iter()
            .map(|f| f.join(&file))
            .find(|p| p.is_file())?;
        Some(Self {
            program,
            folders,
            home: home.to_path_buf(),
        })
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.current_dir(&self.home);
        // The contexts say where to go, not what this process was started with.
        for name in ["DOCKER_HOST", "DOCKER_CONTEXT", "BUILDX_BUILDER"] {
            command.env_remove(name);
        }
        if !cfg!(windows)
            && let Ok(path) = std::env::join_paths(&self.folders)
        {
            // Colima starts its own helpers.
            command.env("PATH", path);
        }
        command
    }

    /// What it answers; `None` when it failed.
    fn ask(&self, context: &str, args: &[&str], timeout: Duration) -> Option<String> {
        let mut command = self.command();
        command.args(["--context", context]).args(args);
        run(&mut command, timeout).and_then(|(ok, said)| ok.then_some(said))
    }

    /// The ID of the engine that answers there.
    fn engine(&self, context: &str) -> Option<String> {
        let said = self.ask(context, &["info", "--format", "{{.ID}}"], ASK)?;
        let id = said.trim();
        // Without an engine, some versions say nothing and call that a success.
        (!id.is_empty()).then(|| id.to_owned())
    }

    /// Empties the build cache of the engine itself.
    fn prune_builds(&self, context: &str) -> bool {
        let prune: &[&str] = if self.ask(context, &["buildx", "version"], ASK).is_some() {
            // The builder with the name of the context is the engine's own, unless someone made
            // another with that name: that one can be on a server.
            let builder = self.ask(context, &["buildx", "inspect", context], ASK);
            if !builder.is_some_and(|said| is_own_builder(&said)) {
                return false;
            }
            &["buildx", "prune", "--builder", context, "-a", "-f"]
        } else {
            &["builder", "prune", "-a", "-f"]
        };
        self.ask(context, prune, CLEAN).is_some()
    }

    fn measure(&self, context: &str) -> Option<Engine> {
        let ask = |args: &[&str]| self.ask(context, args, MEASURE);
        let totals = ask(&["system", "df", "--format", "{{json .}}"])?;
        let details = ask(&["system", "df", "-v", "--format", "{{json .}}"])?;
        let mut engine = read(&totals, &details)?;
        engine.name = display_name(context);
        Some(engine)
    }
}

/// Only the builder inside an engine has the driver `docker`.
fn is_own_builder(said: &str) -> bool {
    said.lines()
        .filter_map(|line| line.strip_prefix("Driver:"))
        .map(str::trim)
        .eq(["docker"])
}

/// The contexts with an engine on this computer.
fn contexts(docker: &Tool) -> Vec<String> {
    let mut command = docker.command();
    command.args(["context", "ls", "--format", "{{json .}}"]);
    match run(&mut command, ASK) {
        Some((true, said)) => local_contexts(&said),
        _ => Vec::new(),
    }
}

fn local_contexts(said: &str) -> Vec<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Context {
        name: String,
        docker_endpoint: String,
    }
    let mut names: Vec<String> = said
        .lines()
        .filter_map(|line| serde_json::from_str::<Context>(line).ok())
        .filter(|c| {
            ["unix://", "npipe://"]
                .iter()
                .any(|s| c.docker_endpoint.starts_with(s))
        })
        // One that looks like a flag would be read as one.
        .filter(|c| !c.name.starts_with('-'))
        .map(|c| c.name)
        .collect();
    // It is often another one's socket under a second name: the other has the better name.
    names.sort_by_key(|name| name == "default");
    names
}

fn display_name(context: &str) -> String {
    match context {
        "colima" => "Colima".into(),
        "desktop-linux" | "desktop-windows" => "Docker Desktop".into(),
        "rancher-desktop" => "Rancher Desktop".into(),
        "orbstack" => "OrbStack".into(),
        "default" => "Docker".into(),
        other => other.into(),
    }
}

/// The answers of `docker system df`, short and with `-v`.
fn read(totals: &str, details: &str) -> Option<Engine> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Total {
        r#type: String,
        reclaimable: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Details {
        images: Option<Vec<Image>>,
        volumes: Option<Vec<Used>>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Image {
        repository: String,
        tag: String,
        containers: String,
        unique_size: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Used {
        name: String,
        links: String,
        size: String,
    }
    let details: Details = serde_json::from_str(details).ok()?;
    let mut engine = Engine {
        build_cache: totals
            .lines()
            .filter_map(|line| serde_json::from_str::<Total>(line).ok())
            .find(|t| t.r#type == "Build Cache")
            .map_or(0, |t| bytes(&t.reclaimable)),
        ..Engine::default()
    };
    for image in details.images.unwrap_or_default() {
        if image.containers != "0" {
            continue;
        }
        let nameless = image.repository == "<none>" && image.tag == "<none>";
        let group = if nameless {
            &mut engine.unnamed_images
        } else {
            &mut engine.unused_images
        };
        group.count += 1;
        group.bytes += bytes(&image.unique_size);
    }
    for volume in details.volumes.unwrap_or_default() {
        if volume.links != "0" {
            continue;
        }
        let size = bytes(&volume.size);
        let group = match volume_use(&volume.name) {
            VolumeUse::Cache => &mut engine.cache_volumes,
            VolumeUse::Build => &mut engine.build_volumes,
            VolumeUse::Unknown => {
                engine.other_volumes.count += 1;
                engine.other_volumes.bytes += size;
                continue;
            }
        };
        group.push(Volume {
            name: volume.name,
            bytes: size,
        });
    }
    for volumes in [&mut engine.cache_volumes, &mut engine.build_volumes] {
        volumes.sort_by_key(|v| std::cmp::Reverse(v.bytes));
    }
    Some(engine)
}

#[derive(Debug, PartialEq, Eq)]
enum VolumeUse {
    Cache,
    Build,
    Unknown,
}

/// By the last words of the name ("shop_go-cache"); the first are the project's.
fn volume_use(name: &str) -> VolumeUse {
    const CACHES: &[&str] = &[
        "gocache",
        "gomod",
        "gomodcache",
        "go-build",
        "go-cache",
        "go-mod",
        "cargo-cache",
        "cargo-git",
        "cargo-registry",
        "rustup",
        "sccache",
        "ccache",
        "npm-cache",
        "pnpm-store",
        "yarn-cache",
        "node-modules",
        "pip-cache",
        "uv-cache",
        "gradle-cache",
        "maven-cache",
        "nuget-cache",
    ];
    /// Called a target, but what is in it isn't build output.
    const DATA: &[&str] = &[
        "backup", "restore", "data", "db", "sql", "postgres", "pg", "maria", "mongo", "redis",
        "elastic", "minio", "storage",
    ];
    let name = name.to_lowercase().replace('_', "-");
    let ends = |with: &str| {
        name.strip_suffix(with)
            .is_some_and(|project| project.is_empty() || project.ends_with('-'))
    };
    if CACHES.iter().any(|c| ends(c)) {
        VolumeUse::Cache
    } else if ends("target") && !DATA.iter().any(|w| name.contains(w)) {
        VolumeUse::Build
    } else {
        VolumeUse::Unknown
    }
}

/// "37.69GB", or "38.43GB (83%)".
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a size, rounded by Docker already"
)]
fn bytes(text: &str) -> u64 {
    let text = text.split_whitespace().next().unwrap_or_default();
    let unit = text.find(|c: char| c.is_ascii_alphabetic());
    let (number, unit) = text.split_at(unit.unwrap_or(text.len()));
    let unit = match unit.to_ascii_lowercase().as_str() {
        "b" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "tb" => 1e12,
        _ => return 0,
    };
    (number.parse::<f64>().unwrap_or(0.0) * unit).round() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_engines_on_this_computer_are_asked() {
        let said = r#"{"Name":"default","DockerEndpoint":"unix:///var/run/docker.sock"}
{"Name":"colima","DockerEndpoint":"unix:///home/me/.colima/default/docker.sock"}
{"Name":"production","DockerEndpoint":"ssh://root@example.com"}
{"Name":"old-server","DockerEndpoint":"tcp://10.0.0.5:2376"}
{"Name":"desktop-linux","DockerEndpoint":"npipe:////./pipe/dockerDesktopLinuxEngine"}
not json"#;
        assert_eq!(local_contexts(said), ["colima", "desktop-linux", "default"]);
    }

    #[test]
    fn only_the_builder_inside_the_engine_is_emptied() {
        let own = "Name:          colima\nDriver:        docker\n\nNodes:\nEndpoint:  colima\n";
        assert!(is_own_builder(own));
        for driver in ["docker-container", "remote", "kubernetes"] {
            assert!(!is_own_builder(
                &own.replace("docker\n", &format!("{driver}\n"))
            ));
        }
        assert!(!is_own_builder(""));
    }

    #[test]
    fn a_volume_is_a_cache_only_by_a_name_that_says_so() {
        for name in [
            "shop-gocache",
            "gomod",
            "web_node_modules",
            "ci_cargo-registry",
        ] {
            assert_eq!(volume_use(name), VolumeUse::Cache, "{name}");
        }
        assert_eq!(volume_use("shop-target"), VolumeUse::Build);
        for name in [
            "shop_pgdata",
            "gocache-backup",
            "mygomod2",
            "notgocache",
            "backup-target",
            "postgres-target",
            "shop_db_target",
            "redis-cache",
            "28c764bf6de2734710d12d8fc8a74c9b559c4ec66ec1490a4365aa8fd30d1234",
        ] {
            assert_eq!(volume_use(name), VolumeUse::Unknown, "{name}");
        }
    }

    #[test]
    fn the_answers_of_docker_are_read_and_what_is_used_is_left_out() {
        let totals = r#"{"Reclaimable":"38.88GB (83%)","Type":"Images"}
{"Reclaimable":"39.53GB","Type":"Build Cache"}"#;
        let details = r#"{"Images":[
            {"Repository":"<none>","Tag":"<none>","Containers":"0","UniqueSize":"253.2kB"},
            {"Repository":"<none>","Tag":"<none>","Containers":"1","UniqueSize":"1GB"},
            {"Repository":"shop","Tag":"latest","Containers":"0","UniqueSize":"1.5GB"}],
          "Volumes":[
            {"Name":"a-gocache","Links":"0","Size":"10MB"},
            {"Name":"b-gocache","Links":"0","Size":"2GB"},
            {"Name":"c-gocache","Links":"1","Size":"3GB"},
            {"Name":"shop-target","Links":"0","Size":"5GB"},
            {"Name":"shop_pgdata","Links":"0","Size":"65.46MB"}],
          "Containers":[],"BuildCache":null}"#;
        let engine = read(totals, details).unwrap();
        assert_eq!(engine.build_cache, 39_530_000_000);
        let some = |count, bytes| Several { count, bytes };
        assert_eq!(engine.unnamed_images, some(1, 253_200));
        assert_eq!(engine.unused_images, some(1, 1_500_000_000));
        assert_eq!(engine.other_volumes, some(1, 65_460_000));
        let names = |v: &[Volume]| v.iter().map(|v| v.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&engine.cache_volumes), ["b-gocache", "a-gocache"]);
        assert_eq!(names(&engine.build_volumes), ["shop-target"]);
        assert_eq!(read(totals, "no engine"), None);
    }

    #[test]
    fn sizes_without_a_known_unit_are_nothing() {
        assert_eq!(bytes("0B"), 0);
        assert_eq!(bytes("1.5TB"), 1_500_000_000_000);
        assert_eq!(bytes("N/A"), 0);
        assert_eq!(bytes(""), 0);
    }
}
