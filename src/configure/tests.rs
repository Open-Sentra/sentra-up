use super::*;

#[test]
fn web_browser_manager_has_a_distinct_local_port() {
    let config = "WEB_UID=1000\nWEB_TENANT=default\n";
    assert!(validate_web_env(format!("{config}WEB_MANAGER_BROWSER_PORT=9080").as_bytes()).is_ok());
    for value in ["8095", "0", "65536", "outside.example:9080"] {
        assert!(
            validate_web_env(format!("{config}WEB_MANAGER_BROWSER_PORT={value}").as_bytes())
                .is_err()
        );
    }
}

fn settings() -> Settings {
    Settings {
        interface: "enp7s0".into(),
        tenant: "plant-a".into(),
        uid: 1234,
        port_offset: 100,
        origin: None,
        exchange_url: None,
        appliance_id: None,
        device_session_file: None,
        socb_public_key: None,
        generate_socb_key: true,
        offline_images: Default::default(),
    }
}

#[test]
fn host_profile_renders_operator_and_network_into_separate_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let store = |id: &str, file: &str, body: &str| -> Result<()> {
        let path = root.join(id).join(catalog::engine(id)?.project).join(file);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, body)?;
        Ok(())
    };
    store(
        "control-plane",
        "config/templates/sentra-manager.local-cli.toml",
        "[[auth.local_cli_principals]]\nuid='REPLACE'\ntenant_id='old'\nrole='operator'",
    )?;
    store("control-plane","config/sentra-manager.toml","[auth]\npublic_origin='https://192.168.1.105:3001'\n[security.cors]\nallowed_origins=['https://192.168.1.105:3001']")?;
    store(
        "tap",
        "config/sentra-tap.local-afpacket.toml",
        "[capture]\ninterface='old'\nbackend='af_packet'",
    )?;
    store(
        "physics",
        "deploy/systemd/physics.env.example",
        "TENANT_ID=\nREDIS_URL=redis://127.0.0.1:6379\n",
    )?;
    store(
        "physics",
        "deploy/systemd/sentra-redis.conf",
        "bind 127.0.0.1 -::1\nport 6379\ndir /data/sentra-redis\nappendonly yes\n",
    )?;
    store(
        "cartograph",
        "config/cartograph.production.toml",
        "[context]\nprojection_scopes=[{tenant_id='old',namespace='live'}]\n",
    )?;
    for f in package::supplemental(catalog::engine("cartograph")?) {
        store(
            "cartograph",
            f,
            if f.ends_with(".sql") {
                "-- fixture"
            } else {
                "[[topics]]\nname='sentra.features.v1'\npartitions=12\ncleanup_policy='delete'\nretention_ms=604800000\nmax_message_bytes=8388608"
            },
        )?;
    }
    let mut p = Preview {
        settings: settings(),
        tap_rule_directory: Some(host::TapRules::Packaged),
        address: None,
        interfaces: vec![],
        docker: String::new(),
        ports: ports(100),
        engines: vec![],
        distribution_redis: "active".into(),
        public_key_sha256: None,
        blockers: vec![],
        required_inputs: vec![],
        steps: vec![],
    };
    let packages = catalog::ENGINES
        .iter()
        .map(|e| (e.id.to_owned(), root.join(e.id)))
        .collect();
    let files = render::settings(&p, &packages, &root, host::TapRules::Packaged)?;
    let toml = |s: &String| toml::from_str::<Value>(s);
    let m = toml(&files["/etc/sentra/manager-local-cli.toml"])?;
    assert_eq!(m["auth"]["local_cli_principals"][0]["uid"], 1234);
    assert_eq!(m["auth"]["local_cli_principals"][0]["tenant_id"], "plant-a");
    assert_eq!(
        m["integrations"]["tap"]["base_url"],
        "http://127.0.0.1:9090"
    );
    assert_eq!(
        m["integrations"]["physics"]["base_url"],
        "http://127.0.0.1:8082"
    );
    assert_eq!(
        m["integrations"]["physics"]["health_url"],
        "http://127.0.0.1:8083"
    );
    let desired = &files[render::LOCAL_MANAGER];
    let mut previous = m.clone();
    let integrations = previous["integrations"].as_object_mut().unwrap();
    integrations.remove("tap");
    integrations.remove("physics");
    assert!(render::previous_manager_profile(
        toml::to_string_pretty(&previous)?.as_bytes(),
        desired
    )?);
    assert!(render::previous_manager_profile(
        desired.as_bytes(),
        desired
    )?);
    previous["integrations"]["tap"]["base_url"] = "http://127.0.0.1:9999".into();
    assert!(!render::previous_manager_profile(
        toml::to_string_pretty(&previous)?.as_bytes(),
        desired
    )?);
    assert!(!files.contains_key("/etc/sentra/sentra-manager.toml"));
    let tap = toml(&files["/etc/sentra-tap/sentra-tap.toml"])?;
    assert_eq!(tap["capture"]["interface"], "enp7s0");
    assert_eq!(
        tap["signatures"]["rules_files"][0],
        "/opt/sentra-tap/rules/sentra-up/sentra.rules"
    );
    assert_eq!(
        tap["signatures"]["rules_files"][1],
        "/opt/sentra-tap/rules/sentra-up/local.rules"
    );
    assert_eq!(tap["output"]["kafka"]["topic"], "sentra.features.v1");
    assert!(files["/etc/sentra/physics.env"].contains("REDIS_URL=redis://127.0.0.1:16479\n"));
    assert!(files["/etc/sentra-up/redis.conf"].contains("dir /var/lib/sentra-up-redis\n"));
    assert!(
        files["/etc/sentra-up/topics"].contains("sentra.features.v1 12 delete 604800000 8388608\n")
    );
    p.settings.origin = Some("https://console.example.org".into());
    p.settings.exchange_url = Some("https://auth.example.org/exchange".into());
    p.settings.appliance_id = Some("site-1".into());
    let files = render::settings(&p, &packages, &root, host::TapRules::Packaged)?;
    let m = toml(&files["/etc/sentra/sentra-manager.toml"])?;
    assert!(files[render::WEB_CONFIG].contains(
        "WEB_MANAGER_BROWSER_PORT=8090\nWEB_MANAGER_BROWSER_ORIGIN=https://console.example.org\n"
    ));
    assert_eq!(m["auth"]["public_origin"], "https://console.example.org");
    assert_eq!(
        m["security"]["cors"]["allowed_origins"][0],
        "https://console.example.org"
    );
    assert_eq!(m["auth"]["allow_insecure_private_http"], false);
    Ok(())
}

#[test]
fn web_mode_requires_explicit_secure_settings() {
    let mut s = settings();
    assert!(render::check_web(&s).is_ok());
    s.exchange_url = Some("https://issuer.example/exchange".into());
    assert!(render::check_web(&s).is_err());
    s.appliance_id = Some("device1".into());
    for origin in [
        "http://localhost:3001",
        "https://name:secret@host",
        "https://example.org/ui",
    ] {
        s.origin = Some(origin.into());
        assert!(render::check_web(&s).is_err());
    }
    s.origin = Some("https://console.example.org".into());
    for path in [
        "/tmp/session",
        "/run/secrets/sentra-manager/../secret",
        "/run/secrets/sentra-manager/session\nExecStart=/bad",
    ] {
        s.device_session_file = Some(path.into());
        assert!(render::check_web(&s).is_err());
    }
}
