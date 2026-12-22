//! Release selection is repeated at install time. The UI supplies a tag, never URLs.
use super::*;
use serde::de::DeserializeOwned;

// The first LowSpec release. Every one carries a launcher/core build stamp.
const FIRST_PAIRED_BUILD: &str = "1.0.0";

fn stable(tag: &str) -> Option<SemVer> {
    let version = parse_semver(tag)?;
    (tag == format!("v{}.{}.{}", version.major, version.minor, version.patch)).then_some(version)
}

fn rollback_version(tag: &str) -> Result<SemVer> {
    let version = stable(tag).context("Choose a stable release tag such as v1.5.0")?;
    ensure!(
        version >= parse_semver(FIRST_PAIRED_BUILD).unwrap()
            && version < parse_semver(CURRENT_VERSION).context("Invalid launcher version")?,
        "Choose an older VODKA release from v{FIRST_PAIRED_BUILD} onward"
    );
    Ok(version)
}

pub(super) fn response_text(response: reqwest::blocking::Response, limit: u64) -> Result<String> {
    ensure!(
        allowed_update_url(response.url().as_str()),
        "Unexpected release host"
    );
    let mut text = String::new();
    response.take(limit + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 <= limit,
        "Release response exceeds size limit"
    );
    Ok(text)
}

fn fetch<T: DeserializeOwned>(suffix: &str) -> Result<T> {
    let client = http_client(Duration::from_secs(20))?;
    let response = client
        .get(format!("https://api.github.com/repos/{REPO}/releases{suffix}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .with_context(|| format!("Checking {SOURCE} for releases"))?;
    ensure!(
        response.status().is_success(),
        "{SOURCE} returned HTTP {}",
        response.status()
    );
    serde_json::from_str(&response_text(response, 8 * 1024 * 1024)?)
        .with_context(|| format!("Parsing {SOURCE} release metadata"))
}

fn info(release: GitHubRelease, requested: Option<&str>) -> Result<UpdateInfo> {
    let tag = release.tag_name.as_str();
    ensure!(
        !release.draft && !release.prerelease && stable(tag).is_some(),
        "Expected a stable release"
    );
    if let Some(expected) = requested {
        ensure!(
            tag == expected,
            "Requested {expected}, but {SOURCE} returned {tag}"
        );
    }
    let page = releases_page();
    let release_url = format!("{page}/tag/{tag}");
    ensure!(release.html_url == release_url, "Unexpected release page");
    let asset = |name: &str| -> Result<&GitHubAsset> {
        let mut matches = release
            .assets
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case(name));
        let file = matches
            .next()
            .with_context(|| format!("{tag} is missing {name}"))?;
        ensure!(
            matches.next().is_none() && file.name == name,
            "Ambiguous release asset {name}"
        );
        ensure!(
            file.browser_download_url == format!("{page}/download/{tag}/{name}"),
            "Unexpected {name} URL for {tag}"
        );
        Ok(file)
    };
    let latest_version = tag[1..].to_owned();
    let zip = asset(&asset_name(&latest_version))?;
    let sums = asset(CHECKSUMS_NAME)?;
    ensure!(
        (1..=MAX_RELEASE_ZIP).contains(&zip.size) && (1..=65536).contains(&sums.size),
        "Invalid release asset size"
    );
    Ok(UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        update_available: is_newer(CURRENT_VERSION, &latest_version),
        latest_version,
        release_name: release
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| tag.to_owned()),
        release_url,
        notes: release.body.unwrap_or_default(),
        asset_url: Some(zip.browser_download_url.clone()),
        asset_size: Some(zip.size),
        checksums_url: Some(sums.browser_download_url.clone()),
        source: SOURCE.to_owned(),
    })
}

pub(super) fn release(tag: Option<&str>) -> Result<UpdateInfo> {
    let suffix = match tag {
        Some(tag) => {
            ensure!(stable(tag).is_some(), "Invalid release tag");
            format!("/tags/{tag}")
        }
        None => "/latest".to_owned(),
    };
    info(fetch(&suffix)?, tag)
}

pub(super) fn rollback(tag: &str) -> Result<UpdateInfo> {
    rollback_version(tag)?;
    release(Some(tag)).with_context(|| format!("Could not verify {tag}"))
}

fn eligible(releases: Vec<GitHubRelease>) -> Vec<UpdateInfo> {
    let mut versions = std::collections::BTreeMap::new();
    for release in releases {
        if let Ok(version) = rollback_version(&release.tag_name)
            && let Ok(info) = info(release, None)
        {
            versions.entry(version).or_insert(info);
        }
    }
    versions.into_values().rev().collect()
}

pub fn previous_releases() -> Result<Vec<UpdateInfo>> {
    Ok(eligible(fetch("?per_page=100")?))
}

// The checksum authenticates the ZIP against the release metadata. Check the
// actual payload as well to catch mislabelled or mixed release artifacts.
// LowSpec stamps are `lowspec-<version>`, with an optional suffix such as `-rc1`.
fn build_stamp(exe: &[u8]) -> Result<&[u8]> {
    ensure!(exe.starts_with(b"MZ"), "Not a VODKA executable");
    let mut stamp = None;
    for (offset, _) in exe.iter().enumerate().filter(|(_, b)| **b == b'V') {
        let Some(tail) = exe[offset..].strip_prefix(b"VODKA-BUILD-ID:") else {
            continue;
        };
        let Some(end) = tail.iter().take(64).position(|b| *b == b';') else {
            continue;
        };
        let id = &tail[..end];
        if id.strip_prefix(b"lowspec-").is_some_and(|rest| {
            rest.first().is_some_and(u8::is_ascii_digit)
                && rest.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        }) {
            ensure!(
                stamp.is_none_or(|prev| prev == id),
                "Conflicting VODKA build IDs"
            );
            stamp = Some(id);
        }
    }
    stamp.context("Missing VODKA build ID")
}

// A suffix alone does not prove this is a self-update artifact. The runner
// also carries a build ID, so require the launcher's config filename as well.
// Accept any build ID: a backup we fail to recognize blocks the next update.
pub(super) fn launcher_backup(bytes: &[u8]) -> bool {
    let has = |text: &[u8]| bytes.windows(text.len()).any(|word| word == text);
    bytes.starts_with(b"MZ") && has(b"VODKA-BUILD-ID:") && has(b"launcher-config.json")
}

pub(super) fn verify_pair(tag: &str, core: &[u8], launcher: &[u8]) -> Result<()> {
    rollback_version(tag)?;
    ensure!(
        build_stamp(core)? == build_stamp(launcher)?,
        "Launcher and runner builds do not match"
    );
    verify_version(tag, launcher)
}

pub(super) fn verify_version(tag: &str, launcher: &[u8]) -> Result<()> {
    let version = stable(tag).context("Invalid release tag")?;
    // Tauri writes both file and product versions in VS_FIXEDFILEINFO.
    // Include its resource key and padding to avoid matching a stray DWORD.
    let ms =
        u32::from(u16::try_from(version.major)?) << 16 | u32::from(u16::try_from(version.minor)?);
    let ls = u32::from(u16::try_from(version.patch)?) << 16;
    let fixed: Vec<u8> = [0xfeef04bd, 0x10000, ms, ls, ms, ls]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let key = b"V\0S\0_\0V\0E\0R\0S\0I\0O\0N\0_\0I\0N\0F\0O\0\0\0\0\0";
    ensure!(
        launcher.iter().enumerate().any(|(i, byte)| *byte == 0xbd
            && launcher[..i].ends_with(key)
            && launcher[i..].starts_with(&fixed)),
        "Downloaded launcher does not report version {tag}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(tag: &str) -> GitHubRelease {
        let zip = asset_name(tag.trim_start_matches('v'));
        GitHubRelease {
            tag_name: tag.into(),
            name: None,
            body: None,
            html_url: format!("{}/tag/{tag}", releases_page()),
            draft: false,
            prerelease: false,
            assets: [zip.as_str(), CHECKSUMS_NAME]
                .map(|name| GitHubAsset {
                    name: name.into(),
                    size: 42,
                    browser_download_url: format!("{}/download/{tag}/{name}", releases_page()),
                })
                .into(),
        }
    }

    #[test]
    fn accepts_only_canonical_paired_older_versions() {
        for tag in [
            "1.4.0",
            "v1.4",
            "v01.4.0",
            "V1.4.0",
            "v1.4.0 ",
            "v1.4.0/../",
            "v1.4.0+local",
            "v1.4.1-beta",
            "v0.8.6",
            "v999.0.0",
            &format!("v{CURRENT_VERSION}"),
        ] {
            assert!(rollback_version(tag).is_err(), "{tag}");
        }
        assert!(rollback_version("v1.0.0").is_ok());
    }

    #[test]
    fn history_excludes_incomplete_drafts_and_duplicates_and_sorts_numerically() {
        let mut input: Vec<_> = [
            "v1.0.0", "v1.2.0", "v1.0.0", "v0.8.6", "v1.1.0", "v1.1.1", "v1.3.0", "v1.4.0",
        ]
        .map(fixture)
        .into();
        input[4].draft = true;
        input[5].prerelease = true;
        input[6].assets.pop();
        input[7].assets.remove(0);
        assert_eq!(
            eligible(input)
                .into_iter()
                .map(|i| i.latest_version)
                .collect::<Vec<_>>(),
            ["1.2.0", "1.0.0"]
        );
    }

    #[test]
    fn a_newer_release_is_offered_with_its_own_zip() {
        let found = info(fixture("v999.1.0"), None).unwrap();
        assert!(found.update_available);
        assert_eq!(
            found.asset_url.unwrap(),
            "https://github.com/sazory28/vodka-nomesh-lowspec/releases/download/v999.1.0/vodka-nomesh-lowspec-v999.1.0-win64.zip"
        );
        let same = info(fixture(&format!("v{CURRENT_VERSION}")), None).unwrap();
        assert!(!same.update_available);
    }

    #[test]
    fn release_must_match_requested_tag_and_all_urls() {
        let tag = "v1.4.0";
        assert!(info(fixture(tag), Some(tag)).is_ok());
        assert!(info(fixture(tag), Some("v1.4.1")).is_err());
        let mut bad = fixture(tag);
        bad.assets[1].browser_download_url = fixture("v1.4.1").assets.remove(1).browser_download_url;
        assert!(info(bad, Some(tag)).is_err());
        let mut other = fixture(tag);
        other.html_url = "https://github.com/skuza-oss/vodka/releases/tag/v1.4.0".into();
        assert!(info(other, Some(tag)).is_err());
        let mut dup = fixture(tag);
        dup.assets.push(fixture(tag).assets.remove(0));
        assert!(info(dup, Some(tag)).is_err());
    }

    #[test]
    fn launcher_must_match_tag_and_core_stamp() {
        let core = b"MZ...VODKA-BUILD-ID:lowspec-1.4.0-rc1;";
        let mut exe = core.to_vec();
        for c in "VS_VERSION_INFO\0\0".encode_utf16() {
            exe.extend(c.to_le_bytes());
        }
        for word in [0xfeef04bdu32, 0x10000, 0x10004, 0, 0x10004, 0] {
            exe.extend(word.to_le_bytes());
        }
        verify_pair("v1.4.0", core, &exe).unwrap();
        verify_version("v1.4.0", &exe).unwrap();
        assert!(verify_version("v1.4.1", &exe).is_err());
        exe[29] = b'2';
        assert!(verify_pair("v1.4.0", core, &exe).is_err());
        assert!(build_stamp(b"MZ...VODKA-BUILD-ID:dev;").is_err());
        assert!(build_stamp(b"MZ...VODKA-BUILD-ID:123456789abc-20261212000000;").is_err());
    }

    #[test]
    fn missing_or_null_title_and_notes_use_the_release_tag() {
        for nullable in [false, true] {
            let mut json = serde_json::json!({
                "tag_name":"v1.4.0", "draft":false, "prerelease":false,
                "html_url":"https://github.com/sazory28/vodka-nomesh-lowspec/releases/tag/v1.4.0"
            });
            if nullable {
                json["name"] = serde_json::Value::Null;
                json["body"] = serde_json::Value::Null;
            }
            let mut release: GitHubRelease = serde_json::from_value(json).unwrap();
            release.assets = fixture("v1.4.0").assets;
            let result = info(release, None).unwrap();
            assert_eq!(result.release_name, "v1.4.0");
            assert_eq!(result.notes, "");
        }
    }

    #[test]
    #[ignore = "Live read-only request to GitHub"]
    fn published_releases_are_usable() {
        let latest = release(None).unwrap();
        println!("latest v{}: {:?}", latest.latest_version, latest.asset_url);
        for old in previous_releases().unwrap() {
            let exact = release(Some(&format!("v{}", old.latest_version))).unwrap();
            assert_eq!(old.asset_url, exact.asset_url);
        }
    }
}
