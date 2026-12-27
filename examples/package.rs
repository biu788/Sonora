//! `cargo dist` prepares the next patch release. Run the example directly to rebuild.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct Metadata {
    target_directory: PathBuf,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    license: Option<String>,
    manifest_path: PathBuf,
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    ensure!(status.success(), "{command:?} failed ({status})");
    Ok(())
}

fn output(command: &mut Command) -> Result<Vec<u8>> {
    let result = command.output()?;
    ensure!(
        result.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(result.stdout)
}

fn cargo(subcommand: &str) -> Command {
    let mut cmd = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cmd.args([subcommand, "--locked"]);
    cmd
}

fn prepare_version(current: &str) -> Result<String> {
    let Some(arg) = env::args().nth(1) else {
        return Ok(current.into());
    };
    ensure!(arg == "--next", "Unexpected argument: {arg}");
    let (series, patch) = current
        .rsplit_once('.')
        .context("Expected major.minor.patch")?;
    let tags = String::from_utf8(output(Command::new("git").args([
        "tag",
        "--list",
        &format!("v{series}.*"),
    ]))?)?;
    let latest = tags
        .lines()
        .filter_map(|tag| tag.rsplit_once('.')?.1.parse::<u32>().ok())
        .max()
        .context("Missing release tags for this series. Run git fetch --tags first.")?;
    // Retry a failed build with the same version until it has a release tag.
    if patch.parse::<u32>()? > latest {
        return Ok(current.into());
    }
    let next = format!(
        "{series}.{}",
        latest.checked_add(1).context("Patch overflow")?
    );
    let mut edits = Vec::new();
    for file in [
        "Cargo.toml",
        "Cargo.lock",
        "README.md",
        "README.en.md",
        "docs/guide.md",
    ] {
        let text = fs::read_to_string(file)?;
        let updated = match file {
            "Cargo.toml" | "Cargo.lock" => {
                // Dependencies can have the same version as Sonora.
                let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
                let package = |v: &str| format!("name = \"sonora\"{newline}version = \"{v}\"");
                text.replacen(&package(current), &package(&next), 1)
            }
            _ => text.replace(current, &next),
        };
        ensure!(
            text != updated,
            "Missing Sonora version {current} in {file}"
        );
        edits.push((file, updated));
    }
    for (file, text) in edits {
        fs::write(file, text)?;
    }
    println!("Sonora {current} -> {next}");
    Ok(next)
}

fn notices(packages: Vec<Package>, version: &str) -> Result<String> {
    // Only ship notices for runtime dependencies. Metadata gives the exact
    // source directory, including when Cargo uses a custom registry or vendor tree.
    let tree = String::from_utf8(output(
        cargo("tree").args(["--prefix", "none", "--format", "{p}", "--edges", "normal"]),
    )?)?;
    let mut dependencies = tree
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some(format!("{} {}", parts.next()?, parts.next()?))
        })
        .collect::<BTreeSet<_>>();
    let mut entries = BTreeSet::new();
    let mut texts = BTreeMap::<String, BTreeSet<String>>::new();
    for package in packages {
        let id = format!("{} v{}", package.name, package.version);
        if !dependencies.remove(&id) {
            continue;
        }
        entries.insert(format!(
            "{id}|{}",
            package.license.as_deref().unwrap_or("see notice")
        ));
        let dir = package
            .manifest_path
            .parent()
            .context("Invalid manifest path")?;
        let mut paths = Vec::new();
        for item in fs::read_dir(dir)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().to_ascii_lowercase();
            if item.file_type()?.is_file()
                && matches!(
                    name.split(['.', '-', '_']).next(),
                    Some("license" | "licence" | "notice" | "copyright" | "copying")
                )
            {
                paths.push(item.path());
            }
        }
        if package.name == "opusic-sys" {
            paths.push(dir.join("opus/COPYING"));
        }
        for path in paths {
            let body = fs::read_to_string(&path).with_context(|| path.display().to_string())?;
            let text = body.trim().trim_start_matches('\u{feff}');
            if !text.is_empty() {
                texts.entry(text.to_owned()).or_default().insert(format!(
                    "{} {} / {}",
                    package.name,
                    package.version,
                    path.strip_prefix(dir)?.display()
                ));
            }
        }
    }
    ensure!(
        dependencies.is_empty(),
        "Missing dependency sources: {dependencies:?}"
    );
    let mut result = format!(
        "Sonora {} - Copyright (c) 2026 biu788\n{} - No warranty\nSource: {}/tree/v{}\n\n{}\nSonora - third-party packages and notices\n",
        version,
        env!("CARGO_PKG_LICENSE"),
        env!("CARGO_PKG_REPOSITORY"),
        version,
        include_str!("../LICENSE")
    );
    for entry in entries {
        result.push_str(&format!("{entry}\n"));
    }
    for (body, files) in texts {
        let labels = files.into_iter().collect::<Vec<_>>().join(", ");
        result.push_str(&format!(
            "\n----------------------------------\n{labels}\n{body}\n"
        ));
    }
    Ok(result)
}

fn main() -> Result<()> {
    env::set_current_dir(env!("CARGO_MANIFEST_DIR"))?;
    let version = prepare_version(env!("CARGO_PKG_VERSION"))?;
    run(cargo("run").args(["--release", "--example", "icons"]))?;
    let metadata: Metadata = serde_json::from_slice(&output(cargo("metadata").args([
        "--format-version",
        "1",
        "--filter-platform",
        "x86_64-pc-windows-msvc",
    ]))?)?;
    let licenses = notices(metadata.packages, &version)?;
    fs::create_dir_all("target")?;
    fs::write("target/sonora-licenses.txt", &licenses)?;
    run(cargo("test")
        .args(["--release", "--lib", "--bins"])
        .env("SONORA_PACKAGED", "1"))?;
    run(cargo("build")
        .args(["--release", "--bins"])
        .env("SONORA_PACKAGED", "1"))?;
    for (bin, name) in [("client", "Sonora"), ("server", "Sonora Server")] {
        let built = metadata
            .target_directory
            .join("release")
            .join(format!("{bin}.exe"));
        ensure!(
            output(Command::new(&built).arg("--licenses"))? == licenses.as_bytes(),
            "License resource mismatch in {name}"
        );
        let entry = format!("{name}/{name}.exe");
        let portable = Path::new("portable").join(&entry);
        fs::create_dir_all(portable.parent().unwrap())?;
        fs::copy(built, portable)?;
        // Explicitly name the executable so local configs, keys and logs never ship.
        let archive = format!("{name} {version}.zip");
        let temp = format!("{archive}.{}.zip", std::process::id());
        run(Command::new("tar.exe").args(["-a", "-cf", &temp, "-C", "portable", &entry]))?;
        ensure!(
            String::from_utf8(output(Command::new("tar.exe").args(["-tf", &temp]))?)?.trim()
                == entry,
            "Unexpected ZIP contents in {temp}"
        );
        fs::rename(temp, &archive)?;
        println!("Created {archive}");
    }
    Ok(())
}
