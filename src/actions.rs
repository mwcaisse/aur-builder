use crate::config::{Config, NonEmptyString};
use crate::docker::commands::DEFAULT_DOCKER_CONFIG_PATH;
use crate::docker::config::{DockerConfig, Repository, Signing, write_docker_config_to_file};
use crate::file_utils::sha256_hash_file;
use crate::package_parser;
use crate::package_parser::Package;
use crate::pgp_utils::get_key_id_from_private_key_file;
use colored::*;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus};
use tempfile::NamedTempFile;

pub fn run_clean(config: Config, to_keep: u32) {
    println!(
        "Cleaning up old versions of packages! Keeping at most {} versions",
        to_keep
    );

    let clean_status = Command::new("paccache")
        .arg("-rv")
        .arg("-c")
        .arg(&config.repository.path.as_str())
        .arg("-k")
        .arg(to_keep.to_string())
        .status()
        .expect("Failed to clean up old versions of packages :(");

    println!(
        "Finished cleaning up old versions of packages! with status: {}",
        clean_status
    );
}

pub fn run_create_repo(config: &Config) {
    println!(
        "Creating repository at path: {}",
        config.repository.path.as_str()
    );

    // TODO: Should make sure that the parent directories in `repo_path` exist before calling `repo-add`
    let ref repo_path = create_repository_file_path(config);

    let mut command = Command::new("repo-add");

    add_signing_args_to_repo_command(&mut command, config);

    command.arg(repo_path);

    let status = command.status().expect("Failed to create repository :(");

    println!(
        "Finished creating repository {}! with status: {}",
        repo_path, status
    );
}

// TODO: Should probably borrow config in the other functions in here as well
pub fn run_remove_packages(config: &Config, packages: &[&str]) {
    println!("Removing the following packages: {:?}", packages);

    let status = remove_packages_internal(config, packages);

    println!("Finished removing packages! with status: {}", status);
}

fn remove_packages_internal(config: &Config, packages: &[&str]) -> ExitStatus {
    let mut command = Command::new("repo-remove");

    command.arg("--remove");

    add_signing_args_to_repo_command(&mut command, config);

    let repo_path = create_repository_file_path(config);
    command.arg(repo_path);
    command.args(packages);

    let status = command.status().expect("Failed to remove packages :(");
    status
}

fn add_signing_args_to_repo_command(command: &mut Command, config: &Config) {
    // if signing is enabled, pass sign flag + key flag
    if config.signing.enabled {
        command.arg("-s");
        command.arg("-k");
        command.arg(
            get_key_id_from_private_key_file(config.signing.key_path.clone().unwrap().as_str())
                .unwrap(),
        );
    }
}

pub fn run_remove_orphans(config: &Config) {
    /*

       - We'll need to get a list of all current packages in the AUR
       - We'll need to get a list of all packages in the local repository

        To get all current AUR packages:
            https://wiki.archlinux.org/title/Aurweb_RPC_interface
            This file (https://aur.archlinux.org/packages.gz) contains a list of all packages in the AUR, seperated by line break

        To get all packages in the local repository:
            The local repository file, is an archive file. Inside there is folder for each package.
            The folder for the package has a `desc` file inside, which contains metadata about the package.
            Including the package name.

    */

    let orphaned_packages = get_orphaned_packages(config);

    // Confirm that the user wants to continue and remove the orphaned packages

    println!(
        "The following packages are orphaned and will be removed: {:?}",
        orphaned_packages
    );
    print!("Proceed with removing them? [Y/n] ");
    io::stdout().flush().ok();
    let mut input = String::new();
    let read_result = io::stdin().read_line(&mut input);

    if !read_result.is_ok() || input.trim().to_lowercase() != "y" {
        return;
    }

    //user agreed, remove the orphans
    let status = remove_packages_internal(
        config,
        orphaned_packages
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<&str>>()
            .as_slice(),
    );

    println!(
        "Finished removing orphaned packages! with status: {}",
        status
    );
}

fn get_orphaned_packages(config: &Config) -> Vec<String> {
    let repo_path = create_repository_file_path(config);
    let our_packages = package_parser::get_packages_from_arch_database(&repo_path);
    let aur_packages = package_parser::get_all_aur_packages();

    let mut orphaned_packages: Vec<String> = Vec::new();
    for package in our_packages {
        let package_name = package.name.as_str();
        // Ignore package names that end in `-debug` as they are sometimes created as part of the build of the normal package
        // TODO: need to figure out how to differentiate these from actual packages with -debug at the end
        if !aur_packages.contains(package_name) && !package_name.ends_with("-debug") {
            orphaned_packages.push(package.name);
        }
    }

    orphaned_packages
}

fn create_repository_file_path(config: &Config) -> String {
    let mut path = PathBuf::from(config.repository.path.as_str());
    // TODO: Probably need to handle different database archive extensions (not just assume .db.tar.xz)
    path.push(format!("{}.db.tar.xz", config.repository.name.as_str()));

    return path.to_string_lossy().to_string();
}

pub fn run_add_packages(config: &Config, packages: &[&str]) {
    println!("Adding the following packages: {:?}", packages);

    let mut aur_builder_command = vec!["docker", "add"];
    aur_builder_command.extend_from_slice(packages);
    let command_status = run_docker_image(config, &aur_builder_command);

    println!("Finished adding packages! with status: {}", command_status);
}

pub fn run_update(config: &Config) {
    println!("Performing update on all packages!");

    let command_status = run_docker_image(config, &["docker", "update"][..]);

    println!(
        "Finished updating all packages! with status: {}",
        command_status
    );
}

pub fn run_rebuild_all(config: &Config) {
    println!("Performing rebuild on all packages!");

    let command_status = run_docker_image(config, &["docker", "rebuild"][..]);

    println!(
        "Finished rebuilding all packages! with status: {}",
        command_status
    );
}

pub fn run_rebuild(config: &Config, packages: &[&str]) {
    let mut aur_builder_command = vec!["docker", "rebuild"];
    aur_builder_command.extend_from_slice(packages);
    let command_status = run_docker_image(config, &aur_builder_command);

    println!(
        "Finished rebuilding given packages! with status: {}",
        command_status
    );
}

fn create_docker_image_config(
    config: &Config,
    repository_mount_path: &str,
    signing_key_mount_path: Option<&str>,
    signing_public_key_mount_path: Option<&str>,
) -> DockerConfig {
    DockerConfig {
        repository: Repository {
            name: config.repository.name.clone(),
            path: NonEmptyString::from_known_str(repository_mount_path),
        },
        signing: Signing {
            enabled: config.signing.enabled,
            key_path: signing_key_mount_path.map(NonEmptyString::from_known_str),
            public_key_path: signing_public_key_mount_path.map(NonEmptyString::from_known_str),
        },
        additional_trusted_keys: config.additional_trusted_keys.clone(),
    }
}

fn add_mirrorlist_mount(command: &mut Command, path: &str) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    if !path.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        ));
    }
    let source = path
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path is not valid UTF-8"))?;

    // Docker parses --mount as CSV. Quote the entire source field, including "source=".
    let source = source.replace('"', "\"\"");
    command.arg("--mount").arg(format!(
        r#"type=bind,"source={source}",destination=/etc/pacman.d/mirrorlist,readonly"#
    ));
    Ok(())
}

fn run_docker_image(config: &Config, aur_builder_command: &[&str]) -> ExitStatus {
    let docker_image = format!(
        "{}:{}",
        config.image.name.as_str(),
        config.image.tag.as_str()
    );

    let mut update_command = Command::new("docker");
    update_command.arg("run");
    if let Some(path) = &config.image.mirrorlist_path {
        let path = path.as_str();
        add_mirrorlist_mount(&mut update_command, path).unwrap_or_else(|err| {
            eprintln!("Invalid image.mirrorlist_path '{path}': {err}");
            std::process::exit(1);
        });
    }

    // if we are configured to always pull, pull the image before we run it
    if config.image.always_pull {
        let pull_command = Command::new("docker")
            .arg("pull")
            .arg(&docker_image)
            .status()
            .expect("Failed to update image :(");

        println!("Pulled image! with status: {}", pull_command);
    }

    // Now we shall run the docker image itself
    const REPO_MOUNT_PATH: &str = "/repo";
    const SIGNING_KEY_MOUNT_PATH: &str = "/aur-builder-keys/signing.key";
    const SIGNING_PUBLIC_KEY_MOUNT_PATH: &str = "/aur-builder-keys/signing.pub";

    add_mount_arg(
        &mut update_command,
        &config.repository.path.as_str(),
        REPO_MOUNT_PATH,
    );

    println!("Signing enabled!: {}", &config.signing.enabled.to_string());

    if config.signing.enabled {
        // add the public and private key mounts
        //TODO: Should add some checking that the signing values are set
        add_mount_arg(
            &mut update_command,
            &config.signing.key_path.as_ref().unwrap().as_str(),
            SIGNING_KEY_MOUNT_PATH,
        );
        add_mount_arg(
            &mut update_command,
            &config.signing.public_key_path.as_ref().unwrap().as_str(),
            SIGNING_PUBLIC_KEY_MOUNT_PATH,
        );
    }

    let docker_config = create_docker_image_config(
        &config,
        REPO_MOUNT_PATH,
        if config.signing.enabled {
            Some(SIGNING_KEY_MOUNT_PATH)
        } else {
            None
        },
        if config.signing.enabled {
            Some(SIGNING_PUBLIC_KEY_MOUNT_PATH)
        } else {
            None
        },
    );

    let docker_config_file =
        NamedTempFile::new().expect("Failed to create temporary docker config file");

    write_docker_config_to_file(&docker_config, docker_config_file.path().to_str().unwrap());

    add_mount_arg(
        &mut update_command,
        docker_config_file.path().to_str().unwrap(),
        DEFAULT_DOCKER_CONFIG_PATH,
    );

    update_command
        .arg(&docker_image)
        .args(aur_builder_command)
        .status()
        .expect("Failed to update packages :(")
}

fn add_mount_arg(command: &mut Command, source: &str, destination: &str) {
    command.args([
        "--mount",
        format!("type=bind,source={},destination={}", source, destination).as_str(),
    ]);
}

pub fn list(config: &Config) {
    let repo_path = create_repository_file_path(config);
    let repo_packages = package_parser::get_packages_from_arch_database(&repo_path);

    println!("\n\n");
    print_list_of_packages(repo_packages.iter())
}
pub fn search(config: &Config, search_term: &str) {
    let repo_path = create_repository_file_path(config);
    let repo_packages = package_parser::get_packages_from_arch_database(&repo_path);

    let filtered_packages = repo_packages.iter().filter(|p| p.name.contains(search_term));

    println!("\n\n");
    print_list_of_packages(filtered_packages);
}

fn print_list_of_packages<'a>(packages: impl Iterator<Item=&'a Package>) {
    for package in packages {
        println!("{} {}", package.name.bold(), package.version.blue());
        if let Some(description) = &package.description {
            println!("\t{}", description);
        }
    }
}

pub fn validate(config: &Config) {
    let repo_path = create_repository_file_path(config);
    let repo_directory = config.repository.path.as_str();
    let repo_packages = package_parser::get_packages_from_arch_database(&repo_path);

    let invalid_packages = repo_packages.iter().filter(|p| !validate_package_checksum(p, &repo_directory)).collect::<Vec<_>>();

    if invalid_packages.len() == 0 {
        println!("All packages have valid checksums");
        return;
    }

    println!("The following packages have invalid checksums:");
    for package in invalid_packages.iter() {
        println!("{} {}", package.name.bold(), package.version.blue());
    }

    print!("Proceed with rebuilding them? [Y/n] ");
    io::stdout().flush().ok();
    let mut input = String::new();
    let read_result = io::stdin().read_line(&mut input);

    if !read_result.is_ok() || input.trim().to_lowercase() != "y" {
        return;
    }

    run_rebuild(config, invalid_packages.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().as_slice());
    println!("Rebuilt invalid packages!")
}

fn validate_package_checksum(package: &Package, repo_directory: &str) -> bool {
    let mut package_file_path = PathBuf::from(repo_directory);
    package_file_path.push(&package.file_name);

    let hash = sha256_hash_file(&package_file_path);

    hash.eq_ignore_ascii_case(&package.sha_256_checksum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mirrorlist_is_mounted_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mirrors, local");
        std::fs::write(&path, "Server = https://example.org/$repo/os/$arch\n").unwrap();
        let mut command = Command::new("docker");

        add_mirrorlist_mount(&mut command, path.to_str().unwrap()).unwrap();

        let mount = format!(
            r#"type=bind,"source={}",destination=/etc/pacman.d/mirrorlist,readonly"#,
            path.display()
        );
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["--mount", mount.as_str()]
        );
    }

    #[test]
    fn test_mirrorlist_must_be_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut command = Command::new("docker");
        for (path, kind) in [
            (dir.path().to_owned(), io::ErrorKind::InvalidInput),
            (dir.path().join("missing"), io::ErrorKind::NotFound),
        ] {
            let error = add_mirrorlist_mount(&mut command, path.to_str().unwrap()).unwrap_err();
            assert_eq!(error.kind(), kind);
        }
        assert!(command.get_args().next().is_none());
    }
}
