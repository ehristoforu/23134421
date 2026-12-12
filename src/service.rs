use anyhow::{Context, Result};
use std::path::PathBuf;

pub fn install(system: bool) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let path = unit_path(system);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let exe = std::env::current_exe().context("cannot resolve current executable")?;
        let unit = unit_text(&exe, system);
        std::fs::write(&path, unit)?;
        systemctl(system, &["daemon-reload"]);
        systemctl(system, &["enable", "--now", "ramster.service"]);
        println!("installed {}", path.display());
        Ok(())
    }
    #[cfg(windows)]
    {
        windows_install()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = system;
        anyhow::bail!("service install is supported on Linux and Windows only")
    }
}

pub fn uninstall(system: bool) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        systemctl(system, &["disable", "--now", "ramster.service"]);
        let path = unit_path(system);
        if path.exists() {
            std::fs::remove_file(&path)?;
            systemctl(system, &["daemon-reload"]);
        }
        println!("uninstalled {}", path.display());
        Ok(())
    }
    #[cfg(windows)]
    {
        windows_uninstall()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = system;
        anyhow::bail!("service uninstall is supported on Linux and Windows only")
    }
}

pub fn start(system: bool) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        systemctl(system, &["start", "ramster.service"]);
        Ok(())
    }
    #[cfg(windows)]
    {
        windows_start()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = system;
        anyhow::bail!("service start is supported on Linux and Windows only")
    }
}

pub fn stop(system: bool) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        systemctl(system, &["stop", "ramster.service"]);
        Ok(())
    }
    #[cfg(windows)]
    {
        windows_stop()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = system;
        anyhow::bail!("service stop is supported on Linux and Windows only")
    }
}

pub fn status(system: bool) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        systemctl(system, &["status", "--no-pager", "ramster.service"]);
        Ok(())
    }
    #[cfg(windows)]
    {
        windows_status()
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = system;
        anyhow::bail!("service status is supported on Linux and Windows only")
    }
}

pub fn run_dispatcher() -> Result<()> {
    #[cfg(windows)]
    {
        windows_dispatcher()
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!("service run is a Windows-only entry point")
    }
}

#[cfg(target_os = "linux")]
fn unit_text(exe: &std::path::Path, system: bool) -> String {
    let executable = exe
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let mode = if system { " --system" } else { "" };
    format!(
        "[Unit]\nDescription=ramster memory guard\nAfter=graphical-session.target\nStartLimitIntervalSec=300\nStartLimitBurst=5\n\n[Service]\nType=simple\nExecStart=\"{executable}\" auto{mode}\nRestart=on-failure\nRestartSec=5s\nLimitMEMLOCK=64M\n\n[Install]\nWantedBy=default.target\n"
    )
}

#[cfg(target_os = "linux")]
fn unit_path(system: bool) -> PathBuf {
    if system {
        return PathBuf::from("/etc/systemd/system/ramster.service");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config/systemd/user/ramster.service")
}

#[cfg(target_os = "linux")]
fn systemctl(system: bool, args: &[&str]) {
    let mut command = std::process::Command::new("systemctl");
    if !system {
        command.arg("--user");
    }
    let _ = command.args(args).status();
}

#[cfg(windows)]
const SERVICE_NAME: &str = "ramster";

#[cfg(windows)]
fn windows_install() -> Result<()> {
    use std::ffi::OsString;
    use std::time::Duration;
    use windows_service::service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl,
        ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType,
        ServiceType,
    };
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let exe = std::env::current_exe()?;
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from("ramster memory guard"),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: vec![OsString::from("service"), OsString::from("run")],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let service = manager.create_service(&info, ServiceAccess::CHANGE_CONFIG)?;
    let _ =
        service.set_description("ramster prevents desktop freezes and OOM under memory pressure");
    let actions = vec![
        ServiceAction {
            action_type: ServiceActionType::Restart,
            delay: Duration::from_secs(5),
        },
        ServiceAction {
            action_type: ServiceActionType::Restart,
            delay: Duration::from_secs(10),
        },
        ServiceAction {
            action_type: ServiceActionType::Restart,
            delay: Duration::from_secs(30),
        },
    ];
    let failure = ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
        reboot_msg: None,
        command: None,
        actions: Some(actions),
    };
    let _ = service.update_failure_actions(failure);
    println!("installed Windows service {SERVICE_NAME}");
    Ok(())
}

#[cfg(windows)]
fn open_service(
    access: windows_service::service::ServiceAccess,
) -> Result<windows_service::service::Service> {
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    Ok(manager.open_service(SERVICE_NAME, access)?)
}

#[cfg(windows)]
fn windows_uninstall() -> Result<()> {
    use windows_service::service::{ServiceAccess, ServiceState};
    let service =
        open_service(ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE)?;
    if service.query_status()?.current_state != ServiceState::Stopped {
        let _ = service.stop();
    }
    service.delete()?;
    println!("uninstalled Windows service {SERVICE_NAME}");
    Ok(())
}

#[cfg(windows)]
fn windows_start() -> Result<()> {
    use windows_service::service::ServiceAccess;
    let service = open_service(ServiceAccess::START)?;
    service.start(&[] as &[&str])?;
    println!("started Windows service {SERVICE_NAME}");
    Ok(())
}

#[cfg(windows)]
fn windows_stop() -> Result<()> {
    use windows_service::service::ServiceAccess;
    let service = open_service(ServiceAccess::STOP)?;
    service.stop()?;
    println!("stopped Windows service {SERVICE_NAME}");
    Ok(())
}

#[cfg(windows)]
fn windows_status() -> Result<()> {
    use windows_service::service::ServiceAccess;
    let service = open_service(ServiceAccess::QUERY_STATUS)?;
    let status = service.query_status()?;
    println!("{SERVICE_NAME}: {:?}", status.current_state);
    Ok(())
}

#[cfg(windows)]
windows_service::define_windows_service!(ffi_service_main, ramster_service_main);

#[cfg(windows)]
fn windows_dispatcher() -> Result<()> {
    use windows_service::service_dispatcher;
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)?;
    Ok(())
}

#[cfg(windows)]
fn ramster_service_main(_arguments: Vec<std::ffi::OsString>) {
    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::time::Duration;
    use windows_service::service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};

    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_handler = stop.clone();
    let handler = move |event| -> ServiceControlHandlerResult {
        match event {
            ServiceControl::Stop => {
                stop_for_handler.store(true, Ordering::SeqCst);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };
    let Ok(status_handle) = service_control_handler::register(SERVICE_NAME, handler) else {
        return;
    };
    let _ = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });
    let _ = crate::cmd::guard::run_service_loop(&stop);
    let _ = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn platform_linux_service_unit_is_valid() {
        let unit = unit_text(Path::new("/usr/bin/ramster"), true);
        assert!(unit.contains("ExecStart=\"/usr/bin/ramster\" auto --system"));
        assert!(unit.contains("Restart=on-failure"));
        assert!(unit.contains("WantedBy=default.target"));
        let user = unit_text(Path::new("/usr/bin/ramster"), false);
        assert!(user.contains("auto\n"));
    }

    #[test]
    fn platform_linux_service_unit_escapes_quotes() {
        let unit = unit_text(Path::new("/tmp/a\"b/ramster"), false);
        assert!(unit.contains(r#"ExecStart="/tmp/a\"b/ramster" auto"#));
        assert!(!unit.contains("ExecStart=\"/tmp/a\"b/ramster\""));
    }

    #[test]
    fn platform_linux_unit_paths_are_fixed() {
        assert_eq!(
            unit_path(true),
            PathBuf::from("/etc/systemd/system/ramster.service")
        );
        let user = unit_path(false);
        assert!(user.ends_with(".config/systemd/user/ramster.service"));
    }
}
