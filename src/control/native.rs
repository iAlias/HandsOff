//! Fixed native launchers only. Never pass model text to a command interpreter
//! or let a child inherit the MCP transport.
use std::process::Stdio;

use tokio::process::Command;
use url::Url;

use super::*;

pub(super) fn focused(observation: &Observation, target: &str) -> bool {
    observation.active_window.as_ref().is_some_and(|window| {
        !target.is_empty()
            && (window.id == target
                || window.title.eq_ignore_ascii_case(target)
                || window
                    .app
                    .as_deref()
                    .is_some_and(|app| app.eq_ignore_ascii_case(target)))
    })
}

/// A browser by kind, not by name. Looked up as a name it finds "Tor Browser".
pub(super) fn any_browser(target: &str) -> bool {
    [
        "browser",
        "web browser",
        "browser web",
        "default browser",
        "browser predefinito",
        "internet browser",
    ]
    .iter()
    .any(|name| target.trim().eq_ignore_ascii_case(name))
}

/// A dry run opens nothing, and says so to the user and to the model.
pub(super) fn rehearse(intent: &str, target: &str) -> ResultMsg {
    eprintln!("dry run: {intent} {target}");
    ResultMsg::Failed(
        "Dry run: nothing was opened. Do not try another way. Tell the user, in their \
         language, that dry run is on and what would have been opened."
            .into(),
    )
}

pub(super) async fn launch(intent: &str, target: &str) -> Result<(), ControlError> {
    // The system opens a page in the default browser, whichever it is.
    let (intent, target) = if intent == "launch_app" && any_browser(target) {
        ("open_url", "https://www.google.com/")
    } else {
        (intent, target)
    };
    let mut command = launcher(intent, target)?;
    // Checked like the others, but no program does this one reliably.
    #[cfg(target_os = "windows")]
    if intent == "focus_window" {
        let name = target.to_owned();
        let found = tokio::task::spawn_blocking(move || crate::desktop::focus_window(&name)).await;
        return match found {
            Ok(true) => Ok(()),
            _ => Err(
                DesktopError::Backend("no open window with that name came forward".into()).into(),
            ),
        };
    }
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await
        .map_err(|err| DesktopError::Unavailable(err.to_string()))?;
    if !status.success() {
        return Err(DesktopError::Backend(format!("{intent} failed: {status}")).into());
    }
    Ok(())
}

fn launcher(intent: &str, target: &str) -> Result<Command, ControlError> {
    if target.trim().is_empty()
        || target.trim().starts_with('-')
        || target.contains(char::is_control)
    {
        return Err(ControlError::InvalidRequest("Invalid native target".into()));
    }
    if intent == "open_url"
        && !Url::parse(target)
            .is_ok_and(|url| matches!(url.scheme(), "https" | "http") && url.has_host())
    {
        return Err(ControlError::InvalidRequest(
            "Expected an HTTP or HTTPS URL".into(),
        ));
    }
    if intent == "launch_app" && target.contains(['/', '\\']) {
        return Err(ControlError::InvalidRequest(
            "Expected an application name".into(),
        ));
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    let mut command;
    #[cfg(target_os = "linux")]
    {
        command = match intent {
            "open_url" => Command::new("xdg-open"),
            "launch_app" => Command::new("gtk-launch"),
            "focus_window" => {
                let mut focus = Command::new("wmctrl");
                focus.arg("-a");
                focus
            }
            _ => return Err(ControlError::InvalidRequest("Unknown intent".into())),
        };
        command.arg(target);
    }
    #[cfg(target_os = "macos")]
    {
        command = Command::new("open");
        if intent != "open_url" {
            command.arg("-a");
        }
        command.arg(target);
    }
    #[cfg(target_os = "windows")]
    {
        if intent == "launch_app" {
            command = Command::new("powershell.exe");
            command.env("HANDSOFF_APP", target).args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$t = $env:HANDSOFF_APP.Trim(); \
                 $exts = @($env:PATHEXT -split ';' | Where-Object { $_ }); \
                 $cmd = Get-Command -Name $t -CommandType Application -ErrorAction SilentlyContinue | Where-Object { $_.Source -and (Test-Path -LiteralPath $_.Source -PathType Leaf) -and ($exts -contains [System.IO.Path]::GetExtension($_.Source)) } | Select-Object -First 1; \
                 if ($cmd) { try { Start-Process -FilePath $cmd.Source -ErrorAction Stop; exit 0 } catch { exit 1 } }; \
                 $exe = if ($t -match '\\.exe$') { $t } else { $t + '.exe' }; \
                 foreach ($root in @('HKCU:', 'HKLM:')) { \
                     $p = (Get-ItemProperty -LiteralPath ($root + '\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\' + $exe) -ErrorAction SilentlyContinue).'(default)'; \
                     if ($p) { \
                         $p = [Environment]::ExpandEnvironmentVariables($p.Trim('\"')); \
                         if (Test-Path -LiteralPath $p -PathType Leaf) { try { Start-Process -FilePath $p -ErrorAction Stop; exit 0 } catch { exit 1 } } \
                     } \
                 }; \
                 $apps = @(Get-StartApps); \
                 $app = $apps | Where-Object { $_.AppID -ieq $t } | Select-Object -First 1; \
                 if (-not $app) { $app = $apps | Where-Object { $_.Name -ieq $t } | Select-Object -First 1 }; \
                 if (-not $app) { $app = $apps | Where-Object { $_.Name.IndexOf($t, [System.StringComparison]::OrdinalIgnoreCase) -ge 0 } | Select-Object -First 1 }; \
                 if ($app) { $arg = 'shell:AppsFolder\\' + $app.AppID; Start-Process -FilePath explorer.exe -ArgumentList ('\"' + $arg.Replace('\"', '\"\"') + '\"'); exit 0 }; \
                 exit 1",
            ]);
        } else {
            // explorer.exe opens it too, but always exits with 1.
            command = Command::new("rundll32.exe");
            command.args(["url.dll,FileProtocolHandler", target]);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    return Err(DesktopError::Unavailable(format!("Unsupported intent: {intent}")).into());
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn native_commands_keep_targets_in_one_argument() {
        for (intent, target, program, args) in [
            (
                "open_url",
                "https://example.org/?a=1&b=2",
                "xdg-open",
                vec!["https://example.org/?a=1&b=2"],
            ),
            (
                "launch_app",
                "org.example.Editor",
                "gtk-launch",
                vec!["org.example.Editor"],
            ),
            (
                "focus_window",
                "Draft & Notes",
                "wmctrl",
                vec!["-a", "Draft & Notes"],
            ),
        ] {
            let command = launcher(intent, target).unwrap();
            assert_eq!(command.as_std().get_program(), program);
            assert_eq!(command.as_std().get_args().collect::<Vec<_>>(), args);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_launch_app_passes_target_via_env_to_powershell() {
        let chrome = launcher("launch_app", "Google Chrome").unwrap();
        let firefox = launcher("launch_app", "Mozilla Firefox").unwrap();
        let chrome_cmd = chrome.as_std();
        let firefox_cmd = firefox.as_std();
        assert_eq!(chrome_cmd.get_program(), "powershell.exe");
        assert_eq!(firefox_cmd.get_program(), "powershell.exe");
        let chrome_envs: Vec<_> = chrome_cmd.get_envs().collect();
        let firefox_envs: Vec<_> = firefox_cmd.get_envs().collect();
        assert!(chrome_envs.contains(&(
            std::ffi::OsStr::new("HANDSOFF_APP"),
            Some(std::ffi::OsStr::new("Google Chrome"))
        )));
        assert!(firefox_envs.contains(&(
            std::ffi::OsStr::new("HANDSOFF_APP"),
            Some(std::ffi::OsStr::new("Mozilla Firefox"))
        )));
        assert_eq!(
            chrome_cmd.get_args().collect::<Vec<_>>(),
            firefox_cmd.get_args().collect::<Vec<_>>()
        );

        let url = launcher("open_url", "https://example.org").unwrap();
        assert_eq!(url.as_std().get_program(), "rundll32.exe");
    }

    /// One window is minimized, and the other is then behind it. The second has
    /// an invisible space in its title, as Edge does.
    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn a_window_asked_for_by_name_comes_to_the_front() {
        let _windows = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; \
                 $a = New-Object Windows.Forms.Form; $a.Text = 'Page - Zebra' + [char]0x200b + ' Quagga'; \
                 $b = New-Object Windows.Forms.Form; $b.Text = 'Letter - Okapi'; $b.WindowState = 'Minimized'; \
                 $a.Show(); $b.Show(); [Windows.Forms.Application]::Run($b)",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let desktop = crate::desktop::platform_desktop().unwrap();
        for (name, title) in [
            ("okapi", "Letter - Okapi"),
            ("Zebra Quagga", "Page - Zebra Quagga"),
        ] {
            let mut front = String::new();
            // Nothing is there at first: the program that shows them is slow to start.
            for _ in 0..120 {
                if launch("focus_window", name).await.is_ok() {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    let seen = desktop.observe(CaptureRequest::default()).await.unwrap();
                    front = seen.active_window.map(|w| w.title).unwrap_or_default();
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            assert_eq!(front, title);
        }
        for not_a_name in ["agga", "Zebra Quaggas", "HandsOff has no such window"] {
            assert!(launch("focus_window", not_a_name).await.is_err());
        }
    }

    #[test]
    fn invalid_targets_are_rejected_before_creating_a_native_command() {
        for (intent, target) in [
            ("open_url", "file:///tmp/document"),
            ("open_url", "text without a scheme"),
            ("launch_app", "/tmp/program"),
            ("launch_app", "-h"),
            ("launch_app", " -h"),
            ("focus_window", "  "),
            ("focus_window", "foo\nbar"),
        ] {
            assert!(matches!(
                launcher(intent, target),
                Err(ControlError::InvalidRequest(_))
            ));
        }
    }
}
