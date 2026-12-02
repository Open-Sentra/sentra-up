use super::*;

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
