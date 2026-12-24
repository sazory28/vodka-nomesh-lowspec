use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const MAX_MEMBER: u64 = 192 * 1024 * 1024;

struct Member {
    name: &'static str,
    in_archive: &'static str,
    sha256: &'static str,
}

impl Member {
    const fn new(name: &'static str, in_archive: &'static str, sha256: &'static str) -> Self {
        Self {
            name,
            in_archive,
            sha256,
        }
    }
}

enum Source {
    Archive {
        url: &'static str,
        pin: Option<&'static str>,
    },
    Files {
        base: &'static str,
    },
}

#[derive(Clone, Copy)]
struct LicenseFile {
    name: &'static str,
    in_archive: Option<&'static str>,
    url: Option<&'static str>,
    sha256: &'static str,
}

impl LicenseFile {
    const fn archive_or_url(
        name: &'static str,
        in_archive: &'static str,
        url: &'static str,
        sha256: &'static str,
    ) -> Self {
        Self {
            name,
            in_archive: Some(in_archive),
            url: Some(url),
            sha256,
        }
    }

    const fn archive_only(
        name: &'static str,
        in_archive: &'static str,
        sha256: &'static str,
    ) -> Self {
        Self {
            name,
            in_archive: Some(in_archive),
            url: None,
            sha256,
        }
    }

    const fn from_url(name: &'static str, url: &'static str, sha256: &'static str) -> Self {
        Self {
            name,
            in_archive: None,
            url: Some(url),
            sha256,
        }
    }
}

struct Package {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    source: Source,
    members: &'static [Member],
    /// Optional license texts saved beside the runtime without blocking install or status.
    licenses: &'static [LicenseFile],
}

const PACKAGES: &[Package] = &[
    Package {
        id: "agility",
        title: "Direct3D 12 Agility SDK 1.620.2",
        detail: "Microsoft’s Direct3D 12 runtime.",
        folder: "D3D12",
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg",
            pin: None,
        },
        members: &[
            Member::new(
                "D3D12Core.dll",
                "build/native/bin/x64/D3D12Core.dll",
                "70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "c30b054818f141f016901bbb6260069bed3bdb0ee30bbad52f389258ec1a50af",
            ),
        ],
        licenses: &[],
    },
    Package {
        id: "sdl",
        title: "SDL3 3.4.20",
        detail: "Window and controller support.",
        folder: "",
        source: Source::Archive {
            url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip",
            pin: None,
        },
        members: &[
            Member::new(
                "SDL3.dll",
                "SDL3.dll",
                "66844F10251CC1C10619ED5D8E4E3224F564900EE6D69BA87D63DE782ADDAE40",
            ),
            Member::new(
                "sdl3-license.txt",
                "LICENSE.txt",
                "1c040b8271b37e5076359f8fd54240e371114112924d2df81ef87c7d6a1dfdfd",
            ),
        ],
        licenses: &[],
    },
    Package {
        id: "dlss",
        title: "NVIDIA DLSS 310.9.16",
        detail: "DLSS upscaling for GeForce RTX.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member::new(
            "nvngx_dlss.dll",
            "",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        )],
        licenses: &[LicenseFile::from_url(
            "LICENSE.txt",
            "https://raw.githubusercontent.com/NVIDIA/DLSS/9981c6350dc58c0ce21f024fd65e31e851c31689/LICENSE.txt",
            "d4216e39ebef5f9b50a6712ebb37beeb5379862a67733a9999c651f21592aaf0",
        )],
    },
    Package {
        id: "dlss-rr",
        title: "NVIDIA DLSS Ray Reconstruction 310.9.16",
        detail: "Reduces noise in reflections and lighting on RTX cards.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member::new(
            "nvngx_dlssd.dll",
            "",
            "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
        )],
        licenses: &[LicenseFile::from_url(
            "LICENSE.txt",
            "https://raw.githubusercontent.com/NVIDIA/DLSS/9981c6350dc58c0ce21f024fd65e31e851c31689/LICENSE.txt",
            "d4216e39ebef5f9b50a6712ebb37beeb5379862a67733a9999c651f21592aaf0",
        )],
    },
    Package {
        id: "dlss-int8",
        title: "DLSS INT8 Accelerator 0.4.3-bugfix2",
        detail: "Speeds up DLSS on RTX 20 and 30 series cards.",
        folder: "dlss-int8",
        source: Source::Archive {
            url: "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip",
            pin: Some("032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860"),
        },
        members: &[
            // Use a private name so Windows only loads the DLL when VODKA requests it.
            Member::new(
                "dlssg_sm86.dll",
                "version.dll",
                "898190fe1521027cd6b3a2a881a2558a993be7dbf9c94ec90c6128e36f634a56",
            ),
            Member::new(
                "dlssg_sm86/backend/sm86_backend.dll",
                "dlssg_sm86/backend/sm86_backend.dll",
                "2e73ff16db16cf75bd9aecfdbe918520c112db4595572602bab0be311e472fdb",
            ),
            Member::new(
                "dlssg_sm86/kernels/fg_kernels.dll",
                "dlssg_sm86/kernels/fg_kernels.dll",
                "1b98a185873edefbfac0fbc2874b1da85289b84c963d340f87c7cc5e7eaff7b3",
            ),
            Member::new(
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "cadee1aa6db3907babdc3285da2aebc4553d92b89c38ba3eae8abd8bba1bea72",
            ),
            Member::new(
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "858ccff96360c3098db9264cd6f13d04a027e09b6ce7ad5bbc297570e824b4f2",
            ),
            Member::new(
                "dlssg_sm86/sr/sr_kernels.dll",
                "dlssg_sm86/sr/sr_kernels.dll",
                "da77fb2ee39137145545511b68a179c85942b32615ddc615dcc4807a9c48801c",
            ),
            Member::new(
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "8be37e0da7a04852a84e45315f7d231ca59a3c3c71f6b4ea9680e883966b3cbf",
            ),
            Member::new(
                "dlssg_sm86/rr/rr_kernels.dll",
                "dlssg_sm86/rr/rr_kernels.dll",
                "66450c1e516c8341323adb95eb4b872b8165ee6bec0edc0c7919368c94d4cc7a",
            ),
            Member::new(
                "THIRD_PARTY_NOTICES.txt",
                "THIRD_PARTY_NOTICES.txt",
                "4963071aad4988b4b2323a35eb36ae0fbb23faba3d50be03cf0d85313f5206b9",
            ),
        ],
        licenses: &[],
    },
    Package {
        id: "fsr",
        title: "AMD FidelityFX 2.4.0",
        detail: "FSR upscaling and 2× frame generation.",
        folder: "fsr",
        source: Source::Files {
            base: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin",
        },
        members: &[
            Member::new(
                "amd_fidelityfx_loader_dx12.dll",
                "",
                "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
            ),
            Member::new(
                "amd_fidelityfx_upscaler_dx12.dll",
                "",
                "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
            ),
            Member::new(
                "amd_fidelityfx_framegeneration_dx12.dll",
                "",
                "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
            ),
        ],
        licenses: &[],
    },
    Package {
        id: "helixsr",
        title: "HelixSR 3.4.1 (HLX FSR 4.1.2)",
        detail: "Optional FSR 4.1.2 upscaling (Full and Lite) for GPUs without native FSR 4.",
        folder: "fsr-hlx",
        source: Source::Archive {
            url: "https://github.com/lonewolf0622/HelixSR/releases/download/v3.4.1/HelixSR-3.4.1.zip",
            pin: Some("31ab3fcee0aa385712c123c6717dc579c60aeaeff40f705dbe91753f96ac46da"),
        },
        members: &[
            Member::new(
                "full/amd_fidelityfx_upscaler_dx12.dll",
                "HelixSR-3.4.1/helixsr-scaler/OptiScaler/custom/HLX FSR 4 Full/ffx/amd_fidelityfx_upscaler_dx12.dll",
                "31d59a0f95bcdaf268d2f37ed6885c05037ad07b4d07131bb29835365d70fc57",
            ),
            Member::new(
                "full/hlx_fsr4.ini",
                "HelixSR-3.4.1/helixsr-scaler/OptiScaler/custom/HLX FSR 4 Full/ffx/hlx_fsr4.ini",
                "d78dc1d929ed10b0d3fb2c9a9c5f8e420a9339a0f4fd5c261720eb49b392cab7",
            ),
            Member::new(
                "lite/amd_fidelityfx_upscaler_dx12.dll",
                "HelixSR-3.4.1/HLX-FSR4/amd_fidelityfx_upscaler_dx12.dll",
                "8b3def5f363e3221c484ef6d196360c4695ac0ea66c02d8a88c26f51fc63fc94",
            ),
        ],
        licenses: &[
            LicenseFile::from_url(
                "LICENSE",
                "https://raw.githubusercontent.com/lonewolf0622/HelixSR/v3.4.1/LICENSE",
                "82d30560db1603ce4b29c00d1ca3ff43de307e6bfac9497f8ca0c6cb5fb585b2",
            ),
            LicenseFile::from_url(
                "THIRD_PARTY_NOTICES.md",
                "https://raw.githubusercontent.com/lonewolf0622/HelixSR/v3.4.1/THIRD_PARTY_NOTICES.md",
                "c739703921db3f6a23d4ee6cd166db352d351eb5cb6770994c1e6c45f51f1378",
            ),
        ],
    },
    Package {
        id: "xess",
        title: "Intel XeSS 3.0.2",
        detail: "XeSS upscaling and frame generation.",
        folder: "xess",
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            pin: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
        },
        members: &[
            Member::new(
                "libxess.dll",
                "bin/libxess.dll",
                "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7",
            ),
            Member::new(
                "libxess_fg.dll",
                "bin/libxess_fg.dll",
                "ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27",
            ),
            Member::new(
                "libxell.dll",
                "bin/libxell.dll",
                "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "784be42c39a4a4d03cf85d88e15e59d75828fca773ce45b8dbfffbd7eaf208df",
            ),
        ],
        licenses: &[],
    },
    Package {
        id: "streamline",
        title: "NVIDIA Streamline 2.14.16",
        detail: "DLSS frame generation and NVIDIA Reflex.",
        folder: "streamline",
        source: Source::Archive {
            url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
            pin: Some("32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"),
        },
        // Member pins come from the archive verified against the release pin above.
        members: &[
            Member::new(
                "sl.interposer.dll",
                "bin/x64/sl.interposer.dll",
                "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
            ),
            Member::new(
                "sl.common.dll",
                "bin/x64/sl.common.dll",
                "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
            ),
            Member::new(
                "sl.dlss_g.dll",
                "bin/x64/sl.dlss_g.dll",
                "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
            ),
            Member::new(
                "sl.reflex.dll",
                "bin/x64/sl.reflex.dll",
                "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
            ),
            Member::new(
                "sl.pcl.dll",
                "bin/x64/sl.pcl.dll",
                "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
            ),
            Member::new(
                "nvngx_dlssg.dll",
                "bin/x64/nvngx_dlssg.dll",
                "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
            ),
        ],
        licenses: &[
            LicenseFile::archive_or_url(
                "license.txt",
                "license.txt",
                "https://raw.githubusercontent.com/NVIDIA-RTX/Streamline/v2.14.16/license.txt",
                "7b6f23e7d6f3ad6292f9308d2b42cdc3d82ae4e9b2abb55f230279d83bedd43d",
            ),
            LicenseFile::archive_or_url(
                "3rd-party-licenses.md",
                "3rd-party-licenses.md",
                "https://raw.githubusercontent.com/NVIDIA-RTX/Streamline/v2.14.16/3rd-party-licenses.md",
                "cb251639994465f31d2178c16acedf1ff4f9cef1c370a09782ed36d4c86c1dca",
            ),
            LicenseFile::archive_only(
                "nvngx_dlss.license.txt",
                "bin/x64/nvngx_dlss.license.txt",
                "3027f23ca5a46dd9cb8183fbd522983a86f64d7daac5982912bf9f214671f294",
            ),
            LicenseFile::archive_only(
                "reflex.license.txt",
                "bin/x64/reflex.license.txt",
                "ebf83c07fb3b2939908c3795d887afde3161c89a28ba391724efc784ce1bdabe",
            ),
        ],
    },
    Package {
        id: "mfg",
        title: "Universal MFG-Unlocker 1.7.3",
        detail: "Enables DLSS frame generation on RTX 20, 30 and 40 series cards.",
        folder: "mfg",
        source: Source::Archive {
            url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
            pin: Some("004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"),
        },
        members: &[Member::new(
            "MFGUnlocker.dll",
            "MFGUnlocker.dll",
            "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
        )],
        licenses: &[],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
enum State {
    Verified,
    Installed,
    Missing,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    status: State,
    missing: Vec<&'static str>,
    mismatched: Vec<&'static str>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    license_warnings: Vec<String>,
}

#[derive(Clone, Serialize)]
struct Progress<'a> {
    id: &'static str,
    message: &'a str,
    bytes: u64,
    total: Option<u64>,
}

fn progress(app: &AppHandle, package: &Package, message: &str, bytes: u64, total: Option<u64>) {
    let _ = app.emit(
        "runtime-progress",
        Progress {
            id: package.id,
            message,
            bytes,
            total,
        },
    );
}

fn hash(source: impl Read) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut source.take(MAX_DOWNLOAD + 1), &mut hash).and_then(|bytes| {
        if bytes > MAX_DOWNLOAD {
            Err(std::io::Error::other("File exceeds the download limit"))
        } else {
            Ok(bytes)
        }
    })?;
    Ok(format!("{:x}", hash.finalize()))
}

fn verify(actual: &str, expected: &str, file: &str) -> Result<()> {
    ensure!(
        actual.eq_ignore_ascii_case(expected),
        "SHA-256 mismatch for {file}. Expected {expected}, received {actual}"
    );
    Ok(())
}

fn status(root: &Path, package: &Package) -> Status {
    let dir = root.join(package.folder);
    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    for member in package.members {
        let file = dir.join(member.name);
        if !file.is_file() {
            missing.push(member.name);
        } else if !File::open(file)
            .ok()
            .and_then(|file| hash(file).ok())
            .is_some_and(|actual| actual.eq_ignore_ascii_case(member.sha256))
        {
            mismatched.push(member.name);
        }
    }
    let status = if !missing.is_empty() {
        State::Missing
    } else if !mismatched.is_empty() {
        State::Installed
    } else {
        State::Verified
    };
    Status {
        id: package.id,
        title: package.title,
        detail: package.detail,
        folder: package.folder,
        status,
        missing,
        mismatched,
        license_warnings: Vec::new(),
    }
}

pub fn list(root: Option<&Path>) -> Vec<Status> {
    PACKAGES
        .iter()
        .map(|package| {
            if let Some(root) = root {
                status(root, package)
            } else {
                Status {
                    id: package.id,
                    title: package.title,
                    detail: package.detail,
                    folder: package.folder,
                    status: State::Missing,
                    missing: package.members.iter().map(|file| file.name).collect(),
                    mismatched: Vec::new(),
                    license_warnings: Vec::new(),
                }
            }
        })
        .collect()
}

// reqwest's outer display often contains only the URL. Classify the causes
// without sending network details or URL parameters to the UI (#819).
fn transfer_problem(error: &(dyn std::error::Error + 'static)) -> String {
    let mut cause = Some(error);
    let mut connection = false;
    while let Some(err) = cause {
        if let Some(request) = err.downcast_ref::<reqwest::Error>() {
            if let Some(code) = request.status() {
                return format!("HTTP error {}.", code.as_u16());
            }
            if request.is_timeout() {
                return "Connection timed out.".into();
            }
            connection |= request.is_connect();
        } else {
            let text = err.to_string().to_ascii_lowercase();
            if text.contains("certificate") || text.contains("unknownissuer") {
                return "Certificate verification failed.".into();
            }
            if text.contains("dns") || text.contains("failed to lookup address") {
                return "DNS lookup failed.".into();
            }
            if err.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) {
                return "Connection timed out.".into();
            }
        }
        cause = err.source();
    }
    if connection { "Connection failed." } else { "Network request failed." }.into()
}

/// Tries again after a failure that `passing` calls temporary: the first
/// name lookup of a session can fail and the next one work.
fn again<T, E>(retries: usize, pause: Duration, passing: impl Fn(&E) -> bool, mut run: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    for _ in 0..retries {
        match run() {
            Err(error) if passing(&error) => std::thread::sleep(pause),
            done => return done,
        }
    }
    run()
}

fn download(
    app: &AppHandle,
    client: &Client,
    package: &Package,
    dir: &Path,
    url: &str,
    name: &str,
) -> Result<NamedTempFile> {
    let problem = |error: &(dyn std::error::Error + 'static)| {
        anyhow::anyhow!("Could not download {}. {}", package.title, transfer_problem(error))
    };
    let mut response = again(2, Duration::from_secs(2), reqwest::Error::is_connect, || client.get(url).send())
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| problem(&error))?;
    let total = response.content_length();
    ensure!(
        total.is_none_or(|bytes| bytes <= MAX_DOWNLOAD),
        "{name} exceeds the download size limit"
    );
    let mut file = NamedTempFile::new_in(dir)?;
    let mut buffer = vec![0u8; 128 * 1024];
    let mut bytes = 0;
    let mut last = Instant::now();
    progress(app, package, name, 0, total);
    loop {
        let read = response.read(&mut buffer).map_err(|error| problem(&error))?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(
            bytes <= MAX_DOWNLOAD,
            "{name} exceeds the download size limit"
        );
        file.write_all(&buffer[..read])?;
        if last.elapsed() >= Duration::from_millis(100) {
            progress(app, package, name, bytes, total);
            last = Instant::now();
        }
    }
    progress(app, package, name, bytes, total);
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

fn file_matches_sha256(path: &Path, expected: &str) -> bool {
    path.is_file()
        && File::open(path)
            .ok()
            .and_then(|file| hash(file).ok())
            .is_some_and(|actual| actual.eq_ignore_ascii_case(expected))
}

fn stage_verified(
    mut source: impl Read,
    parent: &Path,
    name: &str,
    sha256: &str,
) -> Result<NamedTempFile> {
    // Stage on the runtime filesystem so persisting into a subdirectory is atomic.
    let mut output = NamedTempFile::new_in(parent)?;
    let bytes = std::io::copy(&mut source.by_ref().take(MAX_MEMBER + 1), &mut output)?;
    ensure!(bytes <= MAX_MEMBER, "{name} exceeds the file size limit");
    output.seek(SeekFrom::Start(0))?;
    verify(&hash(&mut output)?, sha256, name)?;
    output.as_file().sync_all()?;
    Ok(output)
}

fn stage(source: impl Read, parent: &Path, member: &Member) -> Result<NamedTempFile> {
    stage_verified(source, parent, member.name, member.sha256)
}

type Staged<'a> = Vec<(&'a Member, NamedTempFile)>;

fn extract<'a>(
    mut archive: impl Read + Seek,
    parent: &Path,
    members: &'a [Member],
    pin: Option<&str>,
) -> Result<Staged<'a>> {
    if let Some(pin) = pin {
        verify(&hash(&mut archive)?, pin, "the runtime archive")?;
        archive.seek(SeekFrom::Start(0))?;
    }
    let mut archive = ZipArchive::new(archive).context("Opening the runtime archive")?;
    members
        .iter()
        .map(|member| {
            let entry = archive
                .by_name(member.in_archive)
                .with_context(|| format!("Finding {} in the runtime archive", member.in_archive))?;
            Ok((member, stage(entry, parent, member)?))
        })
        .collect()
}

fn commit(dir: &Path, staged: Staged<'_>) -> Result<()> {
    for (member, file) in staged {
        let destination = dir.join(member.name);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        file.persist(&destination)
            .with_context(|| format!("Installing {}", destination.display()))?;
    }
    Ok(())
}

pub fn attach_license_warnings(statuses: &mut [Status], warnings: &[(&'static str, Vec<String>)]) {
    for (id, items) in warnings {
        if let Some(entry) = statuses.iter_mut().find(|entry| entry.id == *id) {
            entry.license_warnings.extend(items.iter().cloned());
        }
    }
}

fn save_optional_licenses_with<A: Read + Seek>(
    dir: &Path,
    title: &str,
    licenses: &[LicenseFile],
    archive: Option<&mut A>,
    mut fetch: impl FnMut(&str, &str) -> Result<NamedTempFile>,
    mut warn: impl FnMut(&str),
) -> Vec<String> {
    if licenses.is_empty() {
        return Vec::new();
    }
    let mut zip = match archive {
        Some(source) => {
            let _ = source.seek(SeekFrom::Start(0));
            ZipArchive::new(source).ok()
        }
        None => None,
    };
    let mut warnings = Vec::new();
    for license in licenses {
        let destination = dir.join(license.name);
        if file_matches_sha256(&destination, license.sha256) {
            continue;
        }
        let mut staged: Option<NamedTempFile> = None;
        let mut last_error: Option<String> = None;
        if let (Some(in_archive), Some(archive)) = (license.in_archive, zip.as_mut()) {
            match archive
                .by_name(in_archive)
                .with_context(|| format!("Finding {in_archive} in the runtime archive"))
                .and_then(|entry| stage_verified(entry, dir, license.name, license.sha256))
            {
                Ok(file) => staged = Some(file),
                Err(error) => last_error = Some(format!("{error:#}")),
            }
        }
        if staged.is_none()
            && let Some(url) = license.url
        {
            match fetch(url, license.name)
                .and_then(|file| stage_verified(file, dir, license.name, license.sha256))
            {
                Ok(file) => staged = Some(file),
                Err(error) => last_error = Some(format!("{error:#}")),
            }
        }
        let persist_result: Result<()> = match staged {
            Some(file) => (|| {
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent)?;
                }
                file.persist(&destination)
                    .with_context(|| format!("Installing {}", destination.display()))?;
                Ok(())
            })(),
            None => Err(anyhow::anyhow!(
                "{}",
                last_error.unwrap_or_else(|| "Unavailable.".into())
            )),
        };
        if let Err(error) = persist_result {
            let message = format!(
                "Warning: could not save license file {} for {title} ({error:#}). Component was still installed.",
                license.name
            );
            warn(&message);
            warnings.push(message);
        }
    }
    warnings
}

fn lookup(id: &str) -> Result<&'static Package> {
    PACKAGES
        .iter()
        .find(|package| package.id == id)
        .context("Unknown runtime package")
}

fn install_one(
    app: &AppHandle,
    client: &Client,
    root: &Path,
    package: &Package,
    current: &Status,
) -> Result<Vec<String>> {
    let dir = root.join(package.folder);
    fs::create_dir_all(&dir)?;
    let mut archive_file = None;
    let staged = match package.source {
        Source::Archive { url, pin } => {
            let mut file = download(
                app,
                client,
                package,
                &dir,
                url,
                "Downloading official archive",
            )?;
            progress(app, package, "Verifying archive files", 0, None);
            let staged = extract(&mut file, &dir, package.members, pin)?;
            archive_file = Some(file);
            staged
        }
        Source::Files { base } => {
            let mut staged = Vec::new();
            for member in package.members.iter().filter(|member| {
                current.missing.contains(&member.name) || current.mismatched.contains(&member.name)
            }) {
                let file = download(
                    app,
                    client,
                    package,
                    &dir,
                    &format!("{base}/{}", member.name),
                    member.name,
                )?;
                staged.push((member, stage(file, &dir, member)?));
            }
            staged
        }
    };
    progress(app, package, "Installing verified files", 0, None);
    commit(&dir, staged)?;
    Ok(save_optional_licenses_with(
        &dir,
        package.title,
        package.licenses,
        archive_file.as_mut(),
        |url, name| download(app, client, package, &dir, url, name),
        |message| {
            eprintln!("{message}");
            progress(app, package, message, 0, None);
        },
    ))
}

pub fn install(
    app: &AppHandle,
    root: &Path,
    id: Option<&str>,
) -> Result<Vec<(&'static str, Vec<String>)>> {
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .user_agent("LARP Launcher/0.1")
        .build()?;
    let mut all_warnings = Vec::new();
    if let Some(id) = id {
        let package = lookup(id)?;
        let current = status(root, package);
        if current.status != State::Verified {
            let warnings = install_one(app, &client, root, package, &current)?;
            if !warnings.is_empty() {
                all_warnings.push((package.id, warnings));
            }
        }
        return Ok(all_warnings);
    }
    let mut errors = Vec::new();
    for package in PACKAGES {
        let current = status(root, package);
        if current.status == State::Missing {
            match install_one(app, &client, root, package, &current) {
                Ok(warnings) => {
                    if !warnings.is_empty() {
                        all_warnings.push((package.id, warnings));
                    }
                }
                Err(error) => {
                    errors.push(format!("{}: {error:#}", package.title));
                }
            }
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(all_warnings)
}

pub fn import(
    app: &AppHandle,
    root: &Path,
    id: &str,
    files: &[PathBuf],
) -> Result<Vec<(&'static str, Vec<String>)>> {
    let package = lookup(id)?;
    let dir = root.join(package.folder);
    ensure!(!files.is_empty(), "Choose at least one runtime file");
    fs::create_dir_all(&dir)?;
    let mut staged = Vec::new();
    let mut imported_archives = Vec::new();
    for file in files {
        let display = file
            .file_name()
            .context("Missing file name")?
            .to_string_lossy();
        progress(app, package, &format!("Verifying {display}"), 0, None);
        let mut source = File::open(file).with_context(|| format!("Opening {}", file.display()))?;
        let actual = hash(&mut source)?;
        source.seek(SeekFrom::Start(0))?;
        if let Some(member) = package
            .members
            .iter()
            .find(|member| actual.eq_ignore_ascii_case(member.sha256))
        {
            staged.push((member, stage(source, &dir, member)?));
        } else if let Source::Archive { pin, .. } = package.source {
            staged.extend(
                extract(&mut source, &dir, package.members, pin).with_context(|| {
                    format!(
                        "{} is not a verified file or archive for {}",
                        display, package.title
                    )
                })?,
            );
            imported_archives.push(file.clone());
        } else {
            bail!(
                "SHA-256 mismatch: {display} does not match a file for {}",
                package.title
            );
        }
    }
    commit(&dir, staged)?;
    let archive_licenses: Vec<LicenseFile> = package
        .licenses
        .iter()
        .copied()
        .filter(|license| license.in_archive.is_some())
        .collect();
    let mut warnings = Vec::new();
    if !archive_licenses.is_empty() {
        for path in imported_archives {
            if let Ok(mut file) = File::open(&path) {
                warnings.extend(save_optional_licenses_with(
                    &dir,
                    package.title,
                    &archive_licenses,
                    Some(&mut file),
                    |_, _| bail!("License download skipped during local import."),
                    |message| {
                        eprintln!("{message}");
                        progress(app, package, message, 0, None);
                    },
                ));
            }
        }
    }
    let mut all_warnings = Vec::new();
    if !warnings.is_empty() {
        all_warnings.push((package.id, warnings));
    }
    Ok(all_warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_passing_failure_is_tried_again() {
        let attempt = |fail: usize, passing: bool| {
            let mut calls = 0;
            let done = again(2, Duration::ZERO, |_: &()| passing, || {
                calls += 1;
                if calls > fail { Ok(()) } else { Err(()) }
            });
            (done.is_ok(), calls)
        };
        assert_eq!(attempt(0, true), (true, 1));
        assert_eq!(attempt(2, true), (true, 3));
        assert_eq!(attempt(9, true), (false, 3));
        assert_eq!(attempt(1, false), (false, 1));
    }

    #[test]
    fn download_errors_show_a_stable_reason_without_network_details() {
        use std::io::{Error, ErrorKind};
        let tls = Error::other(Error::other("invalid peer certificate: UnknownIssuer"));
        assert_eq!(transfer_problem(&tls), "Certificate verification failed.");
        assert_eq!(transfer_problem(&Error::other("DNS error for private-host")), "DNS lookup failed.");
        assert_eq!(transfer_problem(&Error::from(ErrorKind::TimedOut)), "Connection timed out.");
        assert_eq!(transfer_problem(&Error::other("transport details")), "Network request failed.");
    }

    #[test]
    fn sdl_license_matches_get_runtimes_layout() {
        let temp = tempfile::tempdir().unwrap();
        let sdl = lookup("sdl").unwrap();
        let license = sdl
            .members
            .iter()
            .find(|m| m.in_archive == "LICENSE.txt")
            .unwrap();
        assert_eq!(license.name, "sdl3-license.txt");

        fs::write(temp.path().join("SDL3.dll"), b"placeholder").unwrap();
        fs::write(temp.path().join("LICENSE.txt"), b"unrelated").unwrap();
        assert_eq!(status(temp.path(), sdl).missing, ["sdl3-license.txt"]);
        fs::write(temp.path().join("sdl3-license.txt"), b"placeholder").unwrap();
        let installed = status(temp.path(), sdl);
        assert!(installed.missing.is_empty());
        assert!(installed.mismatched.contains(&"sdl3-license.txt"));
    }

    #[test]
    fn commit_creates_nested_runtime_directories() {
        let temp = tempfile::tempdir().unwrap();
        let member = Member::new(
            "dlssg_sm86/backend/sample.dll",
            "",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        let staged = stage(&b"abc"[..], temp.path(), &member).unwrap();
        commit(temp.path(), vec![(&member, staged)]).unwrap();
        assert_eq!(
            fs::read(temp.path().join(member.name)).unwrap().as_slice(),
            b"abc"
        );
    }

    #[test]
    fn invalid_runtime_file_never_replaces_an_installed_file() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("sample.dll");
        fs::write(&old, "original").unwrap();
        let member = Member::new(
            "sample.dll",
            "",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        );
        assert!(stage("modified".as_bytes(), temp.path(), &member).is_err());
        assert_eq!(fs::read_to_string(old).unwrap(), "original");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    #[test]
    fn helixsr_package_has_pinned_archive_and_nested_variants() {
        let pkg = lookup("helixsr").unwrap();
        assert_eq!(pkg.folder, "fsr-hlx");
        match pkg.source {
            Source::Archive { url, pin } => {
                assert!(url.ends_with("/HelixSR-3.4.1.zip"));
                assert_eq!(
                    pin,
                    Some("31ab3fcee0aa385712c123c6717dc579c60aeaeff40f705dbe91753f96ac46da")
                );
            }
            _ => panic!("helixsr must use Source::Archive"),
        }
        let names: Vec<&str> = pkg.members.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "full/amd_fidelityfx_upscaler_dx12.dll",
                "full/hlx_fsr4.ini",
                "lite/amd_fidelityfx_upscaler_dx12.dll",
            ]
        );
    }

    fn crc32_ieee(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let name_bytes = name.as_bytes();
            let crc = crc32_ieee(data);
            let len = data.len() as u32;
            let name_len = name_bytes.len() as u16;
            let offset = out.len() as u32;

            out.extend_from_slice(&0x0403_4B50_u32.to_le_bytes());
            out.extend_from_slice(&20_u16.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4B50_u32.to_le_bytes());
            central.extend_from_slice(&20_u16.to_le_bytes());
            central.extend_from_slice(&20_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&len.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u16.to_le_bytes());
            central.extend_from_slice(&0_u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4B50_u32.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out
    }

    #[test]
    fn dlss_streamline_and_helixsr_pin_official_licenses_for_same_version() {
        let is_sha256 = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        for (id, version_marker, expected_names) in [
            (
                "dlss",
                "9981c6350dc58c0ce21f024fd65e31e851c31689",
                vec!["LICENSE.txt"],
            ),
            (
                "dlss-rr",
                "9981c6350dc58c0ce21f024fd65e31e851c31689",
                vec!["LICENSE.txt"],
            ),
            (
                "streamline",
                "v2.14.16",
                vec![
                    "license.txt",
                    "3rd-party-licenses.md",
                    "nvngx_dlss.license.txt",
                    "reflex.license.txt",
                ],
            ),
            ("helixsr", "v3.4.1", vec!["LICENSE", "THIRD_PARTY_NOTICES.md"]),
        ] {
            let pkg = lookup(id).unwrap();
            let names: Vec<&str> = pkg.licenses.iter().map(|l| l.name).collect();
            assert_eq!(names, expected_names, "{id}");
            for lic in pkg.licenses {
                assert!(is_sha256(lic.sha256), "{id}/{} sha256", lic.name);
                assert!(
                    lic.in_archive.is_some() || lic.url.is_some(),
                    "{id}/{} needs a source",
                    lic.name
                );
                if let Some(url) = lic.url {
                    assert!(url.starts_with("https://"), "{id}/{} must use https", lic.name);
                    assert!(
                        url.contains(version_marker),
                        "{id}/{} url must pin {version_marker}",
                        lic.name
                    );
                }
            }
        }
        assert_eq!(
            lookup("dlss").unwrap().licenses[0].sha256,
            lookup("dlss-rr").unwrap().licenses[0].sha256
        );
    }

    #[test]
    fn missing_or_invalid_optional_license_warns_without_blocking_status() {
        let temp = tempfile::tempdir().unwrap();
        let pkg = lookup("dlss").unwrap();
        let dir = temp.path().join(pkg.folder);
        fs::create_dir_all(&dir).unwrap();
        // Required member valid while optional LICENSE.txt is missing -> still Verified.
        static REQUIRED: Member = Member::new(
            "sample.dll",
            "",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        static LICENSES: [LicenseFile; 1] = [LicenseFile::from_url(
            "LICENSE.txt",
            "https://example.invalid/LICENSE.txt",
            "d4216e39ebef5f9b50a6712ebb37beeb5379862a67733a9999c651f21592aaf0",
        )];
        let synthetic = Package {
            id: "dlss",
            title: "Synthetic DLSS",
            detail: "",
            folder: "dlss",
            source: Source::Files { base: "https://example.invalid" },
            members: std::slice::from_ref(&REQUIRED),
            licenses: &LICENSES,
        };
        fs::write(dir.join("sample.dll"), b"abc").unwrap();
        assert_eq!(status(temp.path(), &synthetic).status, State::Verified);

        let mut warned = Vec::new();
        let mut no_archive: Option<std::io::Cursor<Vec<u8>>> = None;
        let warnings = save_optional_licenses_with(
            &dir,
            synthetic.title,
            synthetic.licenses,
            no_archive.as_mut(),
            |_, _| bail!("HTTP error 404."),
            |msg| warned.push(msg.to_owned()),
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warned, warnings);
        assert!(warnings[0].contains("LICENSE.txt"));
        assert!(!dir.join("LICENSE.txt").exists());
        assert_eq!(status(temp.path(), &synthetic).status, State::Verified);

        // Wrong SHA-256 must warn and never persist or overwrite an existing file.
        fs::write(dir.join("LICENSE.txt"), b"keep-existing").unwrap();
        let bad_sha = save_optional_licenses_with(
            &dir,
            synthetic.title,
            synthetic.licenses,
            no_archive.as_mut(),
            |_, _| {
                let mut f = NamedTempFile::new_in(&dir)?;
                f.write_all(b"tampered")?;
                f.seek(SeekFrom::Start(0))?;
                Ok(f)
            },
            |_| {},
        );
        assert_eq!(bad_sha.len(), 1);
        assert!(bad_sha[0].contains("SHA-256 mismatch"));
        assert_eq!(fs::read(dir.join("LICENSE.txt")).unwrap(), b"keep-existing");
    }

    #[test]
    fn optional_license_extracts_from_archive_falls_back_to_url_and_skips_verified() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let abc_sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let licenses = [
            LicenseFile::archive_only("from_zip.txt", "docs/from_zip.txt", abc_sha),
            LicenseFile::archive_or_url(
                "fallback.txt",
                "docs/missing.txt",
                "https://example.invalid/fallback.txt",
                abc_sha,
            ),
        ];
        let mut archive = std::io::Cursor::new(stored_zip(&[("docs/from_zip.txt", b"abc")]));
        let mut fetches = 0usize;
        let warnings = save_optional_licenses_with(
            dir,
            "Test Package",
            &licenses,
            Some(&mut archive),
            |_, _| {
                fetches += 1;
                let mut f = NamedTempFile::new_in(dir)?;
                f.write_all(b"abc")?;
                f.seek(SeekFrom::Start(0))?;
                Ok(f)
            },
            |_| {},
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(fetches, 1);
        assert_eq!(fs::read(dir.join("from_zip.txt")).unwrap(), b"abc");
        assert_eq!(fs::read(dir.join("fallback.txt")).unwrap(), b"abc");

        // Second pass skips both files because they already match SHA-256.
        let second = save_optional_licenses_with(
            dir,
            "Test Package",
            &licenses,
            Some(&mut archive),
            |_, _| {
                fetches += 1;
                bail!("must not refetch verified license");
            },
            |_| {},
        );
        assert!(second.is_empty());
        assert_eq!(fetches, 1);
    }
}
