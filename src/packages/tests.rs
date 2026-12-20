use super::*;

#[test]
fn repository_priority_determines_preview_and_install_target() {
    let packages = parse_catalog(
        Source::Repo,
        "priority bat 1.0-1 [installed: 0.9-1]\nextra bat 1.1-1\nextra fzf 3.0-1\n",
    );
    assert_eq!(packages.len(), 2);
    assert!(packages[0].installed);
    assert_eq!(packages[0].target(), "priority/bat");
    // The fixture reports bat as up to date, so pacman would have nothing to do.
    let error = Review::new(Source::Repo, &packages[..1], Cleanup::Orphans)
        .err()
        .unwrap();
    assert_eq!(error, "Already installed and up to date: bat.");
    let review = Review::new(Source::Repo, &packages, Cleanup::Orphans).unwrap();
    assert!(
        review
            .summary
            .contains("sudo pacman -S --needed -- priority/bat extra/fzf")
    );
    assert!(review.summary.contains("Already up to date, skipped: bat"));
}

#[test]
fn install_review_lists_dependencies_and_download_size() {
    let packages = parse_catalog(
        Source::Repo,
        "extra git-delta 0.18.2-2
extra fd 10.3.0-1
",
    );
    let review = Review::new(Source::Repo, &packages, Cleanup::Orphans).unwrap();
    assert!(
        review
            .summary
            .starts_with("Install 2 packages and 1 dependency, up to 3.7 MiB to download:")
    );
    assert!(review.summary.contains(
        "  extra/fd         1.0-1\n+ extra/libgit2    1:1.9.1-1  dependency\n  extra/git-delta  0.18.2-2"
    ));
}

#[test]
fn install_plan_rejects_unexpected_output() {
    assert!(parse_install_plan("extra/foo 1.0-1 12\n there is nothing to do\n").is_ok());
    assert!(parse_install_plan("error: something\n").is_err());
    assert!(parse_install_plan("extra/-foo 1.0-1 12\n").is_err());
    assert!(parse_install_plan("extra/foo 1.0-1 big\n").is_err());
}

#[test]
fn sizes_read_like_pacman() {
    assert_eq!(human_size(512), "512 B");
    assert_eq!(human_size(1536), "1.5 KiB");
    assert_eq!(human_size(3 * 1024 * 1024), "3.0 MiB");
}

#[test]
fn aur_install_stays_in_aur_even_if_a_repository_has_the_same_name() {
    let packages = parse_catalog(Source::Aur, "bat\n");
    let review = Review::new(Source::Aur, &packages, Cleanup::Orphans).unwrap();
    assert!(review.summary.contains("paru -S --aur --needed -- bat"));
}

#[test]
fn protected_kernel_variants_and_firmware_cannot_be_removed() {
    let packages = parse_catalog(Source::Installed, "linux-cachyos-lts 6.12.63-1\n");
    let error = Review::new(Source::Installed, &packages, Cleanup::Orphans)
        .err()
        .unwrap();
    assert!(error.contains("protected package linux-cachyos-lts"));
    assert!(check_protected(&["bat".into(), "linux-firmware-nvidia".into()]).is_err());
}

#[test]
fn removal_review_shows_the_plan_from_pacman() {
    let packages = parse_catalog(Source::Installed, "bat 0.26.0-1\n");
    let review = Review::new(Source::Installed, &packages, Cleanup::Orphans).unwrap();
    assert!(review.summary.contains("sudo pacman -Rns -- bat"));
    assert!(review.summary.contains("Install Reason"));
}

#[test]
fn tools_without_a_fixture_never_reach_the_system() {
    assert_eq!(
        query("yay", &["-Slqa"], false).unwrap_err(),
        "yay is not installed."
    );
}

#[test]
fn update_lines_become_packages_and_noise_is_ignored() {
    let packages = parse_updates(
        "fzf 0.68.0-1 -> 0.69.0-1\nwarning: odd\n-bad 1 -> 2\nyay-bin 1.0-1 -> 1.1-1\n",
        &|name| {
            if name == "fzf" {
                "extra".into()
            } else {
                String::new()
            }
        },
    );
    assert_eq!(packages.len(), 2);
    assert_eq!(packages[0].version, "0.68.0-1 → 0.69.0-1");
    assert_eq!(packages[0].repo, "extra");
    assert_eq!(packages[1].repo, "");
}

#[test]
fn updates_merge_repositories_and_aur_with_repo_names() {
    let packages = list(Source::Updates).unwrap();
    let rows: Vec<_> = packages
        .iter()
        .map(|package| format!("{} {} {}", package.name, package.repo, package.version))
        .collect();
    assert_eq!(
        rows,
        [
            "fzf extra 0.68.0-1 → 0.69.0-1",
            "neovim extra 0.11.6-1 → 0.12.0-1",
            "yay-bin aur 12.5.0-1 → 12.5.1-1"
        ]
    );
}

#[test]
fn upgrade_uses_paru_or_sudo_pacman_and_never_auto_confirms() {
    let paru = Operation::Upgrade { paru: true }.commands();
    assert_eq!(paru[0].0, "paru");
    assert_eq!(paru[0].1, ["-Syu"]);
    let pacman = Operation::Upgrade { paru: false }.commands();
    assert_eq!(pacman[0].0, "sudo");
    assert_eq!(pacman[0].1, ["pacman", "-Syu"]);
    assert!(upgrade_review(&[]).is_err());
}

#[test]
fn aur_catalog_shows_installed_foreign_packages() {
    let mut packages = parse_catalog(Source::Aur, "colis\nparu\nrossignol\n");
    let foreign = parse_catalog(Source::Installed, "paru 2.1.0-1\nrossignol 0.4.0-1\n");
    mark_installed(&mut packages, &foreign);
    let state: Vec<_> = packages
        .iter()
        .map(|package| {
            (
                package.name.as_str(),
                package.installed,
                package.version.as_str(),
            )
        })
        .collect();
    assert_eq!(
        state,
        [
            ("colis", false, ""),
            ("paru", true, "2.1.0-1"),
            ("rossignol", true, "0.4.0-1")
        ]
    );
}
