use super::*;
use std::os::unix::fs::symlink;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn staged_setup_uses_native_layout_and_checks_alias_before_writing() -> Result<()> {
    let image = TempDir::new()?;
    let root = image.path();
    let cli = path(root, CLI_PATH);
    let alias = cli.with_file_name("sentraup");
    fs::create_dir_all(alias.parent().unwrap())?;
    symlink("foreign", &alias)?;
    assert!(setup(root, true).is_err());
    assert!(!cli.try_exists()?);
    assert_eq!(fs::read_link(&alias)?, Path::new("foreign"));
    fs::remove_file(&alias)?;

    setup(root, false)?;
    assert_eq!(hash(&cli)?, hash(&env::current_exe()?)?);
    assert_eq!(fs::metadata(cli)?.mode() & 0o7777, 0o755);
    assert_eq!(fs::read_link(alias)?.as_os_str(), "sentra-up");
    assert_eq!(
        fs::read(path(root, crate::vscode::PATH))?,
        crate::vscode::VSIX
    );
    if cfg!(target_os = "macos") {
        for dir in ["var", "etc", "Library", "System"] {
            assert!(!root.join(dir).try_exists()?);
        }
        assert!(path(root, macos::STATE).join("install.lock").is_file());
        assert!(path(root, macos::RECEIPT).is_file());
    } else {
        assert!(path(root, STATE).join("install.lock").is_file());
        assert!(path(root, "/etc/systemd/system/sentra-up.service").is_file());
        assert!(!path(root, macos::STATE).try_exists()?);
    }
    Ok(())
}

#[test]
fn linux_controller_upgrade_still_requires_matching_units() -> Result<()> {
    let image = TempDir::new()?;
    let root = image.path();
    let exe = root.join("incoming");
    let dest = destination(root, CLI_PATH)?;
    let install = |upgrade| {
        install_linux_controller(
            root,
            exe.clone(),
            &dest,
            Entry::text(b"vsix", crate::vscode::PATH),
            upgrade,
        )
    };
    fs::write(&exe, b"first")?;
    install(false)?;
    let service = path(root, "/etc/systemd/system/sentra-up.service");
    let unit = fs::read(&service)?;
    fs::write(&service, b"foreign service")?;
    fs::write(&exe, b"second")?;
    assert!(install(true).is_err());
    assert_eq!(fs::read(&dest)?, b"first");
    fs::write(service, unit)?;
    install(true)?;
    assert_eq!(fs::read(dest)?, b"second");
    Ok(())
}

#[test]
fn macos_upgrade_requires_an_intact_receipt_and_recorded_cli() -> Result<()> {
    let image = TempDir::new()?;
    let root = image.path();
    let exe = root.join("incoming");
    let cli = path(root, CLI_PATH);
    let receipt = path(root, macos::RECEIPT);
    let vsix = path(root, crate::vscode::PATH);
    let install = |extension: &[u8], upgrade| {
        macos::install(
            root,
            &exe,
            Entry::text(extension, crate::vscode::PATH),
            upgrade,
        )
    };
    fs::write(&exe, b"first")?;
    fs::create_dir_all(cli.parent().unwrap())?;
    fs::write(&cli, b"alien")?;
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755))?;
    for upgrade in [false, true] {
        assert!(install(b"one", upgrade).is_err());
        assert_eq!(fs::read(&cli)?, b"alien");
        assert!(!vsix.try_exists()?);
    }
    fs::remove_file(&cli)?;
    install(b"one", false)?;
    let inode = fs::metadata(&cli)?.ino();
    install(b"one", false)?;
    install(b"one", true)?;
    assert_eq!(fs::metadata(&cli)?.ino(), inode);

    fs::write(&exe, b"second")?;
    assert!(install(b"two", false).is_err());
    // Even a match with the incoming build is not a valid predecessor.
    fs::write(&cli, b"second")?;
    assert!(install(b"two", true).is_err());
    fs::write(&cli, b"first")?;
    let recorded = fs::read(&receipt)?;
    fs::remove_file(&receipt)?;
    assert!(install(b"two", true).is_err());
    publish(root, vec![Entry::text(b"{}", macos::RECEIPT)])?;
    assert!(install(b"two", true).is_err());
    fs::write(&receipt, &recorded)?;
    fs::hard_link(&receipt, root.join("another-link"))?;
    assert!(install(b"two", true).is_err());
    fs::remove_file(root.join("another-link"))?;
    fs::write(&vsix, b"foreign extension")?;
    assert!(install(b"two", true).is_err());
    assert_eq!(fs::read(&cli)?, b"first");
    assert_eq!(fs::read(&vsix)?, b"foreign extension");
    fs::write(&vsix, b"one")?;
    install(b"two", true)?;
    assert_eq!(fs::read(cli)?, b"second");
    assert_eq!(fs::read(vsix)?, b"two");
    assert_ne!(fs::read(receipt)?, recorded);
    Ok(())
}

#[test]
fn macos_recovers_only_the_pinned_bundle() -> Result<()> {
    let image = TempDir::new()?;
    let root = image.path();
    let next = TempDir::new()?;
    let exe = root.join("incoming");
    let install = |root, name, data: &[u8], upgrade| {
        macos::install(root, &exe, Entry::text(data, name), upgrade)
    };
    let old_vsix = "/usr/local/share/sentra-up/vscode/sentra-up-vscode-0.0.1.vsix";
    fs::write(&exe, b"v1")?;
    install(root, old_vsix, b"old", false)?;
    fs::write(&exe, b"v2")?;
    install(next.path(), crate::vscode::PATH, b"new", false)?;
    let record = fs::read(path(next.path(), macos::RECEIPT))?;
    let marker = path(root, macos::PENDING);
    // Stopped after the first publication (new versioned VSIX, old CLI).
    publish(
        root,
        vec![
            Entry::text(&record, macos::PENDING),
            Entry::text(b"new", crate::vscode::PATH),
        ],
    )?;
    fs::write(&exe, b"another v2 build")?;
    assert!(install(root, crate::vscode::PATH, b"new", true).is_err());
    assert_eq!(fs::read(path(root, CLI_PATH))?, b"v1");
    fs::write(&exe, b"v2")?;
    install(root, crate::vscode::PATH, b"new", true)?;
    assert_eq!(fs::read(path(root, CLI_PATH))?, b"v2");
    assert_eq!(fs::read(path(root, old_vsix))?, b"old");
    assert!(!marker.try_exists()?);
    assert_eq!(fs::read(path(root, macos::RECEIPT))?, record);

    // Fresh install interrupted after both files but before the first receipt.
    fs::rename(
        path(next.path(), macos::RECEIPT),
        path(next.path(), macos::PENDING),
    )?;
    assert!(install(next.path(), crate::vscode::PATH, b"different", true).is_err());
    install(next.path(), crate::vscode::PATH, b"new", true)?;
    assert_eq!(fs::read(path(next.path(), macos::RECEIPT))?, record);
    assert!(!path(next.path(), macos::PENDING).try_exists()?);
    Ok(())
}

#[test]
fn macos_state_rejects_symlinks_and_linked_locks() -> Result<()> {
    let image = TempDir::new()?;
    let root = image.path();
    let outside = TempDir::new()?;
    symlink(outside.path(), root.join("private"))?;
    assert!(lock_in(root, macos::STATE).is_err());
    assert_eq!(fs::read_dir(outside.path())?.count(), 0);
    fs::remove_file(root.join("private"))?;
    drop(lock_in(root, macos::STATE)?);
    let lock = path(root, macos::STATE).join("install.lock");
    fs::hard_link(lock, root.join("other"))?;
    assert!(lock_in(root, macos::STATE).is_err());
    Ok(())
}

#[test]
fn shared_upgrade_recovers_only_the_selected_inventory() -> Result<()> {
    let image = TempDir::new()?;
    let pkg = TempDir::new()?;
    let root = image.path();
    let e = crate::catalog::engine("tap")?;
    let mut v = package::Verified {
        engine: e,
        id: "tap-first".into(),
        binary_path: "binary".into(),
        files: Default::default(),
        legacy: false,
    };
    fs::write(
        pkg.path().join("build-record.json"),
        br#"{"version":"1.0.0"}"#,
    )?;
    let binary = pkg.path().join(&v.binary_path);
    fs::write(&binary, b"old executable")?;
    for asset in e.assets {
        let file = pkg.path().join(e.project).join(asset.src);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, b"old asset")?;
    }
    let private_rule = path(root, &TapRules::Standard.file("local.rules"));
    fs::create_dir_all(private_rule.parent().unwrap())?;
    fs::write(&private_rule, b"site rules")?;
    let rules = TapRules::resolve(root, pkg.path(), e)?;
    assert_eq!(rules, TapRules::Packaged);
    let prepare = |v: &package::Verified| prepare_engine(root, pkg.path(), v, Some(rules));
    prepare(&v)?.install(root, Some(b"site config"))?;
    let receipt_file = path(root, &receipt(e));
    let old_receipt = fs::read(&receipt_file)?;
    let exe = path(root, e.executable);
    let example = path(root, &rules.file("example.rules"));
    let rule = path(root, &rules.file("local.rules"));

    v.id = "tap-second".into();
    fs::write(&binary, b"new executable")?;
    fs::write(
        pkg.path().join(e.project).join("config/rules/local.rules"),
        b"new package rule",
    )?;
    fs::write(&example, b"operator edit")?;
    assert!(prepare(&v).is_err());
    assert_eq!(fs::read(&exe)?, b"old executable");
    assert_eq!(fs::read(&receipt_file)?, old_receipt);
    fs::write(&example, b"old asset")?;
    let plan = prepare(&v)?;
    // Simulate an interruption after the first atomic replacement.
    plan.marker.as_ref().unwrap().commit(root)?;
    fs::write(&exe, b"new executable")?;
    assert!(validate_installed(root, e, true).is_err());
    fs::write(&binary, b"different build, same release ID")?;
    assert!(prepare(&v).is_err());
    fs::write(&binary, b"new executable")?;
    prepare(&v)?.install(root, None)?;
    validate_installed(root, e, true)?;
    assert_eq!(fs::read(rule)?, b"new package rule");
    assert_eq!(fs::read(private_rule)?, b"site rules");
    assert_eq!(fs::read(path(root, e.prerequisites[0]))?, b"site config");
    assert_eq!(
        serde_json::from_slice::<Receipt>(&fs::read(receipt_file)?)?.release_id,
        v.id
    );
    assert!(!path(root, &pending(e)).exists());
    prepare(&v)?.install(root, None)?;
    Ok(())
}
