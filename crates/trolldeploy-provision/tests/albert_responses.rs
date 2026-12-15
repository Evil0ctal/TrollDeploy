mod albert {
    use std::fs;
    use trolldeploy_provision::albert::{AlbertClient, AlbertEndpoints, DeviceActivationResponse};
    use trolldeploy_provision::ProvisionError;
    use wiremock::matchers::{header_regex, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fixture(name: &str) -> String {
        fs::read_to_string(format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn client_for(server: &MockServer) -> AlbertClient {
        AlbertClient::with_endpoints(AlbertEndpoints {
            drm_handshake: format!("{}/drmHandshake", server.uri()),
            device_activation: format!("{}/deviceActivation", server.uri()),
        })
    }

    async fn serve(ct: &str, body: String) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/deviceActivation"))
            .and(header_regex("content-type", "multipart/form-data"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, ct))
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn device_activation_parses_normal_xml() {
        let body = fixture("activation_record_normal.xml");
        let server = serve("text/xml; charset=UTF-8", body.clone()).await;
        let r = client_for(&server)
            .device_activation("<plist/>")
            .await
            .unwrap();
        match r {
            DeviceActivationResponse::AcceptedXml { body: b, .. } => assert_eq!(b, body),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn device_activation_returns_response_headers() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/deviceActivation"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("X-Apple-Foo", "bar")
                    .set_body_raw("<plist/>", "APPLICATION/XML"),
            )
            .mount(&server)
            .await;
        let r = client_for(&server)
            .device_activation("<plist/>")
            .await
            .unwrap();
        let DeviceActivationResponse::AcceptedXml { headers, .. } = r else {
            panic!("not xml")
        };
        assert_eq!(
            headers.get("x-apple-foo").and_then(|v| v.as_string()),
            Some("bar")
        );
    }

    #[tokio::test]
    async fn device_activation_buddyml_lock_sets_flag() {
        let server = serve(
            "application/x-buddyml",
            fixture("activation_record_buddyml_lock.xml"),
        )
        .await;
        let r = client_for(&server)
            .device_activation("<plist/>")
            .await
            .unwrap();
        assert!(matches!(
            r,
            DeviceActivationResponse::BuddyML {
                looks_like_activation_lock: true,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn device_activation_buddyml_carrier_clears_flag() {
        let server = serve(
            "application/x-buddyml",
            fixture("activation_record_buddyml_carrier.xml"),
        )
        .await;
        let r = client_for(&server)
            .device_activation("<plist/>")
            .await
            .unwrap();
        assert!(matches!(
            r,
            DeviceActivationResponse::BuddyML {
                looks_like_activation_lock: false,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn device_activation_errors_on_unexpected_content_type() {
        let server = serve("text/html", "<html/>".into()).await;
        let e = client_for(&server)
            .device_activation("<plist/>")
            .await
            .unwrap_err();
        assert!(
            matches!(e, ProvisionError::AlbertUnexpectedContentType(ref s) if s.contains("text/html")),
            "{e:?}"
        );
    }

    #[test]
    fn endpoints_overrides_from_toml() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.toml");
        fs::write(
            &p,
            "[albert]\nallow_custom_host = true\ndrm_handshake = \"https://a.test/h\"\ndevice_activation = \"https://a.test/d\"\n",
        )
        .unwrap();
        let e = AlbertEndpoints::from_config_file(&p).unwrap();
        assert_eq!(e.drm_handshake, "https://a.test/h");
        assert_eq!(e.device_activation, "https://a.test/d");
    }

    #[test]
    fn endpoints_missing_returns_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let e = AlbertEndpoints::from_config_file(&dir.path().join("nope.toml")).unwrap();
        assert_eq!(e, AlbertEndpoints::defaults());
    }

    #[test]
    fn endpoints_partial_per_field() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.toml");
        fs::write(
            &p,
            "[albert]\nallow_custom_host = true\ndrm_handshake = \"https://a.test/h\"\n",
        )
        .unwrap();
        let e = AlbertEndpoints::from_config_file(&p).unwrap();
        assert_eq!(e.drm_handshake, "https://a.test/h");
        assert_eq!(
            e.device_activation,
            AlbertEndpoints::defaults().device_activation
        );
    }

    #[tokio::test]
    async fn ping_hits_configured_drm_url() {
        let server = MockServer::start().await;
        Mock::given(method("HEAD"))
            .and(path("/drmHandshake"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        client_for(&server).ping().await.unwrap();
    }

    fn load(toml: &str) -> Result<AlbertEndpoints, ProvisionError> {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.toml");
        fs::write(&p, toml).unwrap();
        AlbertEndpoints::from_config_file(&p)
    }

    #[test]
    fn config_rejects_non_https() {
        let e = load("[albert]\ndrm_handshake = \"http://albert.apple.com/h\"\n").unwrap_err();
        assert!(
            matches!(e, ProvisionError::InvalidAlbertEndpoint(_)),
            "{e:?}"
        );
    }

    #[test]
    fn config_rejects_off_apple_host_without_allow() {
        let e = load("[albert]\ndevice_activation = \"https://evil.example.com/d\"\n").unwrap_err();
        assert!(
            matches!(e, ProvisionError::InvalidAlbertEndpoint(_)),
            "{e:?}"
        );
        let e = load("[albert]\ndevice_activation = \"https://notapple.com/d\"\n").unwrap_err();
        assert!(
            matches!(e, ProvisionError::InvalidAlbertEndpoint(_)),
            "{e:?}"
        );
    }

    #[test]
    fn config_allows_off_apple_host_with_allow_custom_host() {
        let e = load("[albert]\nallow_custom_host = true\ndevice_activation = \"https://proxy.example.com/d\"\n").unwrap();
        assert_eq!(e.device_activation, "https://proxy.example.com/d");
        // still https-only
        assert!(load("[albert]\nallow_custom_host = true\ndevice_activation = \"http://proxy.example.com/d\"\n").is_err());
    }

    #[test]
    fn config_accepts_https_apple_host() {
        let e = load("[albert]\ndrm_handshake = \"https://albert.apple.com/x/h\"\n").unwrap();
        assert_eq!(e.drm_handshake, "https://albert.apple.com/x/h");
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn from_env_and_config_reads_config_toml_in_config_dir() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("config.toml"),
            "[albert]\ndrm_handshake = \"https://albert.apple.com/z\"\n",
        )
        .unwrap();
        std::env::set_var("TROLLDEPLOY_CONFIG_DIR", dir.path());
        let e = AlbertEndpoints::from_env_and_config();
        std::env::remove_var("TROLLDEPLOY_CONFIG_DIR");
        assert_eq!(e.unwrap().drm_handshake, "https://albert.apple.com/z");
    }
}
