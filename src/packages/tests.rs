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
    let review = Review::new(Source::Repo, &packages[..1], Cleanup::Orphans).unwrap();
    assert!(
        review
            .summary
            .contains("sudo pacman -S --needed -- priority/bat")
    );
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
    assert!(list(Source::Aur).is_err());
}
