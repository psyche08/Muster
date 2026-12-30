use super::*;
use p256::{
    ecdsa::{SigningKey, signature::Signer},
    pkcs8::EncodePublicKey,
};

fn signed_feed(name: &str, data: &[u8]) -> Result<VelopackAssetFeed, Error> {
    let key = SigningKey::from_slice(&[7; 32]).unwrap();
    let public = key
        .verifying_key()
        .to_public_key_pem(Default::default())
        .unwrap();
    let sig: Signature = key.sign(&[name.as_bytes(), b"\n", data].concat());
    let der = sig.to_der();
    assert!(verify_feed(Product::Gpui, name, data, der.as_bytes(), PUBLIC_KEY).is_err());
    verify_feed(Product::Gpui, name, data, der.as_bytes(), &public)
}

#[test]
fn only_a_missing_gpui_index_gets_the_experimental_channel_hint() {
    use reqwest::StatusCode;
    let name = format!("releases.{}.json", Product::Gpui.channel());
    let missing = t!(desktop_update::GPUI_FEED_MISSING);
    assert!(check_response_status(&name, StatusCode::OK).is_ok());
    assert!(matches!(
        check_response_status(&name, StatusCode::NOT_FOUND),
        Err(Error::Other(e)) if e == missing
    ));
    for (resource, status) in [
        (format!("{name}.sig"), StatusCode::NOT_FOUND),
        ("releases.osx-arm64.json".into(), StatusCode::NOT_FOUND),
        (
            "MusterGPUI-1.0.0-gpui-osx-arm64-full.nupkg".into(),
            StatusCode::NOT_FOUND,
        ),
        (name, StatusCode::FORBIDDEN),
    ] {
        assert!(matches!(
            check_response_status(&resource, status),
            Err(Error::Other(e)) if e == t!(desktop_update::SERVER_STATUS, status = status)
        ));
    }
}

#[test]
fn gpui_channel_binds_the_product_platform_and_entry_point() {
    let product = Product::Gpui;
    let channel = product.channel();
    let mut manifest = bundle::Manifest {
        id: "MusterGPUI".into(),
        channel: channel.into(),
        main_exe: if cfg!(windows) {
            "muster-gpui.exe"
        } else {
            "Contents/MacOS/muster-gpui"
        }
        .into(),
        ..Default::default()
    };
    if channel == "unsupported" {
        assert!(!product.matches_manifest(&manifest));
        return;
    }
    assert!(product.matches_manifest(&manifest));
    assert!(!Product::Muster.matches_manifest(&manifest));
    manifest.channel = Product::Muster.channel().into();
    assert!(!product.matches_manifest(&manifest));
    manifest.channel = channel.into();
    manifest.main_exe = "musterd".into();
    assert!(!product.matches_manifest(&manifest));

    let name = format!("releases.{channel}.json");
    let mut data = serde_json::json!({"Assets":[{
        "PackageId":"MusterGPUI", "Type":"Full", "Version":"1.0.0",
        "Size":1, "SHA256":"0".repeat(64), "SHA1":"0".repeat(40),
        "FileName":format!("MusterGPUI-1.0.0-{channel}-full.nupkg")
    }]});
    let bytes = serde_json::to_vec(&data).unwrap();
    let feed = signed_feed(&name, &bytes).unwrap();
    assert!(validate_asset(Product::Muster, &feed.Assets[0]).is_err());
    assert!(signed_feed("releases.osx-arm64.json", &bytes).is_err());
    data["Assets"][0]["PackageId"] = "Muster".into();
    assert!(signed_feed(&name, &serde_json::to_vec(&data).unwrap()).is_err());
    data["Assets"][0]["PackageId"] = "MusterGPUI".into();
    data["Assets"][0]["FileName"] = "MusterGPUI-1.0.0-other-full.nupkg".into();
    assert!(signed_feed(&name, &serde_json::to_vec(&data).unwrap()).is_err());
}

/// Run a copy of this test binary as the viewer inside a disposable older
/// package. The SDK downloads into the isolated HOME. Never apply from a test.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs an older GPUI bundle, private HOME and MUSTER_GPUI_TEST_FEED"]
fn gpui_offline_upgrade() {
    struct Local(std::path::PathBuf);
    impl UpdateSource for Local {
        fn get_release_feed(
            &self,
            channel: &str,
            manifest: &bundle::Manifest,
            _: &str,
        ) -> Result<VelopackAssetFeed, Error> {
            assert_eq!(Product::Gpui.channel(), channel);
            assert!(Product::Gpui.matches_manifest(manifest));
            signed_feed(
                self.0.file_name().unwrap().to_str().unwrap(),
                &std::fs::read(&self.0)?,
            )
        }
        fn download_release_entry(
            &self,
            asset: &VelopackAsset,
            path: &Path,
            _: Option<Sender<i16>>,
        ) -> Result<(), Error> {
            validate_asset(Product::Gpui, asset)?;
            std::fs::copy(self.0.parent().unwrap().join(&asset.FileName), path)?;
            verify_file(path, asset)
        }
    }
    let locator = product::gpui_locator().unwrap();
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(home.starts_with(std::env::temp_dir().canonicalize().unwrap()));
    assert!(locator.get_packages_dir().starts_with(home));
    let path = std::env::var_os("MUSTER_GPUI_TEST_FEED").unwrap();
    let manager = UpdateManager::new(Local(path.into()), None, None).unwrap();
    let UpdateCheck::UpdateAvailable(update) = manager.check_for_updates().unwrap() else {
        panic!("expected a newer version");
    };
    let candidate = Candidate::Velopack {
        product: Product::Gpui,
        manager,
        update,
    };
    let version = candidate.version();
    let prepared = candidate.download().unwrap();
    assert_eq!(prepared.version(), version);
    println!("GPUI {} -> {version} verified", gpui_version().unwrap());
}
