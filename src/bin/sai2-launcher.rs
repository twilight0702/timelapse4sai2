#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("The SAI2 launcher requires Windows.");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = launcher::run() {
        rfd::MessageDialog::new()
            .set_title("SAI2 启动器")
            .set_level(rfd::MessageLevel::Error)
            .set_description(e.to_string())
            .show();
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod launcher {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
    use std::{
        env, fs, io,
        os::windows::{
            io::{FromRawHandle, OwnedHandle},
            process::CommandExt,
        },
        path::{Path, PathBuf},
        process::Command,
    };
    use timelapse4sai2::config::{self, Mode, Preferences};
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::{
            Diagnostics::ToolHelp::*,
            Threading::{
                CREATE_NEW_CONSOLE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    };

    fn choose(settings: bool) -> Option<Mode> {
        let both = "SAI2 + TUI";
        let only = "只开 SAI2";
        let third = if settings { "每次询问" } else { "取消" };
        let result = MessageDialog::new()
            .set_title("SAI2 启动器")
            .set_description(if settings {
                "选择默认启动方式。保存后下次启动生效。"
            } else {
                "这次要打开哪些程序？"
            })
            .set_buttons(MessageButtons::YesNoCancelCustom(
                both.into(),
                only.into(),
                third.into(),
            ))
            .show();
        match result {
            MessageDialogResult::Custom(s) if s == both => Some(Mode::Both),
            MessageDialogResult::Custom(s) if s == only => Some(Mode::SaiOnly),
            MessageDialogResult::Custom(s) if settings && s == third => Some(Mode::Ask),
            _ => None,
        }
    }

    // Compare full executable paths, so a different installation is not mistaken for ours.
    fn running(exe: &Path) -> io::Result<bool> {
        let target = exe.canonicalize()?;
        // SAFETY: snapshot and process handles are checked before ownership transfer.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let _snapshot = OwnedHandle::from_raw_handle(snap);
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                let n = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..n]);
                if target
                    .file_name()
                    .is_some_and(|f| f.eq_ignore_ascii_case(name.as_str()))
                {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                    if !h.is_null() {
                        let _process = OwnedHandle::from_raw_handle(h);
                        let mut buf = vec![0u16; 32768];
                        let mut len = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0 {
                            let path =
                                PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                            if path.canonicalize().as_ref().ok() == Some(&target) {
                                return Ok(true);
                            }
                        }
                    }
                }
                ok = Process32NextW(snap, &mut entry);
            }
        }
        Ok(false)
    }

    pub fn run() -> io::Result<()> {
        let file = config::path()?.with_file_name("launcher.lock");
        fs::create_dir_all(file.parent().unwrap())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(file.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Ok(()),
            Err(fs::TryLockError::Error(e)) => return Err(e),
        }
        let initial = Preferences::load()?;
        let mut prefs = initial.clone();
        let cfg = &mut prefs.launcher;
        if cfg.sai.as_os_str().is_empty() {
            cfg.sai = timelapse4sai2::process::discover(None)
                .map(|p| p.executable_path())
                .unwrap_or_default();
        }
        let arg = env::args().nth(1);
        if !cfg.sai.is_file() || arg.as_deref() == Some("--path") {
            let Some(path) = rfd::FileDialog::new()
                .set_title("选择 SAI2 安装目录中的 sai2.exe")
                .add_filter("SAI2", &["exe"])
                .pick_file()
            else {
                return Ok(());
            };
            if !path
                .file_name()
                .is_some_and(|f| f.eq_ignore_ascii_case("sai2.exe"))
            {
                return Err(io::Error::other("请选择 sai2.exe"));
            }
            cfg.sai = path;

            if arg.as_deref() == Some("--path") {
                prefs.save_changes(&initial)?;
                return Ok(());
            }
        }

        let mode = match arg.as_deref() {
            Some("--settings") => {
                if let Some(m) = choose(true) {
                    cfg.mode = m;
                    prefs.save_changes(&initial)?;
                }
                return Ok(());
            }
            Some("--both") => Mode::Both,
            Some("--sai-only") => Mode::SaiOnly,
            None => cfg.mode,
            _ => {
                return Err(io::Error::other(
                    "支持 --settings、--path、--both、--sai-only",
                ));
            }
        };
        let cfg = prefs.save_changes(&initial)?.launcher;
        let Some(mode) = (if mode == Mode::Ask {
            choose(false)
        } else {
            Some(mode)
        }) else {
            return Ok(());
        };
        let tui = env::current_exe()?.with_file_name("timelapse4sai2.exe");

        if !running(&cfg.sai)? {
            Command::new(&cfg.sai)
                .current_dir(cfg.sai.parent().unwrap())
                .spawn()?;
        }
        if mode == Mode::Both
            && !running(&tui).map_err(|e| io::Error::other(format!("{}  {e}", tui.display())))?
        {
            Command::new(&tui)
                .arg("--tui")
                .env("TIMELAPSE_SAI_STARTING", "1")
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn()?;
        }
        Ok(())
    }
    #[test]
    fn finds_current_executable() {
        assert!(running(&env::current_exe().unwrap()).unwrap());
    }
    #[test]
    fn modes_round_trip() {
        for mode in [Mode::Both, Mode::SaiOnly, Mode::Ask] {
            let data = serde_json::to_vec(&mode).unwrap();
            assert_eq!(serde_json::from_slice::<Mode>(&data).unwrap(), mode);
        }
    }
}
