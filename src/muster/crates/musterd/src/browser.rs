//! Agent Halo browser service. No shell commands, no temporary OS unlock.
use crate::{Daemon, Error};
use muster_proto::v1::{self, op_result::Status, response::Resp};
use std::sync::Arc;

pub fn parse(json: &str) -> Result<muster_browser::Request, Error> {
    if json.len() > muster_browser::MAX_REQUEST {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::BROWSER_REQUEST_TOO_LARGE
        )));
    }
    let request: muster_browser::Request =
        serde_json::from_str(json).map_err(|e| Error::Invalid(e.to_string().into()))?;
    if matches!(request, muster_browser::Request::JumperWhoami {}) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::JUMPERWHOAMI_REQUIRES_LOCAL_BROWSER_CLI
        )));
    }
    request
        .validate()
        .map_err(|e| Error::Invalid(e.to_string().into()))?;
    Ok(request)
}

pub fn permission(request: &muster_browser::Request) -> muster_core::Permission {
    muster_core::Permission::Browser {
        control: request.is_mutation(),
    }
}

#[cfg(windows)]
fn registered_host() -> Option<std::path::PathBuf> {
    use winreg::{RegKey, enums::*};
    let key = format!(
        r"Software\Google\Chrome\NativeMessagingHosts\{}",
        muster_browser::HOST
    );
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
            if let Ok(entry) = RegKey::predef(hive).open_subkey_with_flags(&key, KEY_READ | view)
                && let Ok(path) = entry.get_value::<String, _>("")
            {
                return Some(path.into());
            }
        }
    }
    None
}

pub async fn setup(daemon: &Daemon, install: bool) -> Result<v1::BrowserStatus, Error> {
    let executable =
        std::env::current_exe().map_err(|e| Error::Unavailable(e.to_string().into()))?;
    #[cfg(windows)]
    let (extension, installed) = {
        let manifest = registered_host();
        let dir = manifest
            .as_deref()
            .and_then(std::path::Path::parent)
            .or_else(|| executable.parent())
            .ok_or_else(|| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::INSTALLATION_DIRECTORY_MISSING
                ))
            })?;
        let extension = dir.join("AgentHaloBrowser");
        let installed = manifest
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|m| {
                m["path"] == "muster-browser-host.exe"
                    && m["name"] == muster_browser::HOST
                    && m["allowed_origins"] == serde_json::json!([muster_browser::ORIGIN])
            })
            && dir.join("muster-browser-host.exe").is_file();
        if install && !installed {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::RUN_APPLY_UPDATE_PS1_FROM_EXTRACTED
            )));
        }
        (extension, installed)
    };
    #[cfg(not(windows))]
    let (extension, installed) = {
        let contents = executable
            .parent()
            .and_then(|p| p.parent())
            .ok_or_else(|| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::MUSTER_APP_BUNDLE_UNAVAILABLE
                ))
            })?;
        let extension = contents.join("Resources/AgentHaloBrowser");
        let host = contents.join("Helpers/muster-browser-host");
        let home = std::env::var_os("HOME").ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::HOME_DIRECTORY_UNAVAILABLE
            ))
        })?;
        let manifest_dir = if cfg!(target_os = "macos") {
            std::path::PathBuf::from(home)
                .join("Library/Application Support/Google/Chrome/NativeMessagingHosts")
        } else {
            std::path::PathBuf::from(home).join(".config/google-chrome/NativeMessagingHosts")
        };
        if install {
            if !extension.join("manifest.json").is_file() {
                return Err(Error::Unavailable(muster_agent::display!(
                    daemon_errors::INSTALL_DESKTOP_APP_WITH_BROWSER
                )));
            }
            muster_browser::install_host(&host, &manifest_dir)
                .map_err(|e| Error::Unavailable(e.to_string().into()))?;
        }
        let installed = std::fs::read(manifest_dir.join(format!("{}.json", muster_browser::HOST)))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|m| {
                m["path"].as_str() == host.to_str()
                    && m["allowed_origins"] == serde_json::json!([muster_browser::ORIGIN])
                    && host.is_file()
            });
        (extension, installed)
    };
    let connected = muster_browser::call(
        &muster_browser::socket_in(&daemon.config.dir),
        &muster_browser::Request::Ping {},
    )
    .await
    .is_ok();
    let (message, message_text) = if connected {
        muster_agent::display!(settings_status::BROWSER_CONNECTED)
    } else if installed {
        muster_agent::display!(settings_status::BROWSER_HOST_READY)
    } else {
        muster_agent::display!(settings_status::BROWSER_SET_UP)
    }
    .split();
    Ok(v1::BrowserStatus {
        installed,
        connected,
        extension_path: if extension.join("manifest.json").is_file() {
            extension.to_string_lossy().into_owned()
        } else {
            String::new()
        },
        message,
        message_text,
    })
}

pub async fn call(daemon: &Arc<Daemon>, request: v1::BrowserCallRequest) -> Result<Resp, Error> {
    use muster_proto::Message;
    let operation = parse(&request.json)?;
    if request.op_id.is_empty() || request.op_id.len() > 128 {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::BROWSER_OP_ID_REQUIRED_MAX_128
        )));
    }
    let ledger = daemon.store().ledger();
    let result = |status: Status, message: String, data: String| {
        Resp::OpResult(v1::OpResult {
            status: status as i32,
            message,
            result_id: data,
            ..Default::default()
        })
    };
    match ledger.begin(&request.op_id, "browser.call", &request.encode_to_vec())? {
        muster_store::Begin::Fresh => {
            match muster_browser::call(&muster_browser::socket_in(&daemon.config.dir), &operation)
                .await
            {
                Ok(data) => {
                    let data = data.to_string();
                    ledger.complete(&request.op_id, data.as_bytes())?;
                    Ok(result(Status::Applied, String::new(), data))
                }
                // Keep pending: even a partial type/click must not be replayed.
                Err(error) => Ok(result(Status::Unknown, error.to_string(), String::new())),
            }
        }
        muster_store::Begin::Duplicate(Some(data)) => Ok(result(
            Status::Duplicate,
            String::new(),
            String::from_utf8_lossy(&data).into_owned(),
        )),
        muster_store::Begin::Conflict => Ok(result(
            Status::Rejected,
            "op_id reused with different request".into(),
            String::new(),
        )),
        _ => Ok(result(
            Status::Unknown,
            "previous browser outcome is unknown; not retried".into(),
            String::new(),
        )),
    }
}
