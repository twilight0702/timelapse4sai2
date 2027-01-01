use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use timelapse4sai2::{
    connection::Connection,
    export, process,
    recorder::{self, matching::SessionMatch, storage::Manifest},
};

static PAUSE: AtomicBool = AtomicBool::new(false);

fn input(prompt: &str) -> io::Result<String> {
    print!("{prompt} > ");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Ok("q".into());
    }
    Ok(line.trim().to_ascii_lowercase())
}

fn index(s: &str) -> Option<usize> {
    s.parse::<usize>().ok()?.checked_sub(1)
}

pub(super) fn history(
    root: &Path,
    mut warn: impl FnMut(String),
) -> io::Result<Vec<(PathBuf, Manifest)>> {
    let mut sessions = Vec::new();
    if !root.try_exists()? {
        return Ok(sessions);
    }
    // GUI sessions can live directly in the selected folder. Include them
    // alongside the session-* subdirectories without moving any user data.
    let children = fs::read_dir(root)?.map(|entry| entry.map(|e| e.path()));
    for entry in std::iter::once(Ok(root.to_owned())).chain(children) {
        let dir = entry?;
        let path = dir.join("manifest.json");
        if !path.is_file() {
            continue;
        }
        match fs::read(&path)
            .and_then(|data| serde_json::from_slice::<Manifest>(&data).map_err(io::Error::other))
        {
            Ok(m) => sessions.push((dir, m)),
            Err(e) => warn(format!("无法读取 {}  {e}", path.display())),
        }
    }
    sessions.sort_by_key(|(_, m)| std::cmp::Reverse(m.creation_time_unix_ms));
    Ok(sessions)
}

fn choose(sessions: &[&(PathBuf, Manifest)], prompt: &str) -> io::Result<Option<PathBuf>> {
    if sessions.is_empty() {
        println!("没有可用会话");
        return Ok(None);
    }
    for (i, (dir, m)) in sessions.iter().enumerate() {
        println!(
            "  [{}] {}  {}",
            i + 1,
            m.effective_canvas_name(),
            dir.display()
        );
    }
    let answer = input(prompt)?;
    Ok(index(&answer)
        .and_then(|i| sessions.get(i))
        .map(|s| s.0.clone()))
}

pub(super) fn new_session(root: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    let dir = root.join(format!("session-{}", recorder::timestamp()));
    fs::create_dir(&dir)?;
    Ok(dir)
}

fn menu(prefs: &timelapse4sai2::config::Preferences) -> io::Result<bool> {
    let root = &prefs.directory;
    let sessions = history(root, |w| eprintln!("{w}"))?;
    let connection = Connection::discover(None);
    println!("\n  timelapse4sai2    {} 个历史会话", sessions.len());
    match &connection {
        Ok(c) if c.canvases().is_empty() => println!("请在 SAI2 中打开画布"),
        Ok(c) => {
            for (i, a) in c.canvases().iter().enumerate() {
                let n = sessions
                    .iter()
                    .filter(|(_, m)| {
                        SessionMatch::classify(m, a, None, c.process.pid) == SessionMatch::SamePath
                    })
                    .count();
                println!(
                    "  [{}] {}  {}×{}  可续录 {} 个",
                    i + 1,
                    a.name,
                    a.width,
                    a.height,
                    n
                );
            }
        }
        Err(e) => println!("SAI2 未连接  {e}"),
    }
    let answer = input("画布编号  [E] 历史导出  [回车] 刷新  [Q] 退出")?;
    if answer == "q" {
        return Ok(false);
    }
    if answer == "e" {
        if let Some(dir) = choose(&sessions.iter().collect::<Vec<_>>(), "导出编号，回车返回")?
        {
            let output = dir.join(format!("export-{}.mp4", recorder::timestamp()));
            match export::run(&dir, &output, prefs.export.clone()) {
                Ok(report) => {
                    for warning in report.warnings {
                        eprintln!("{warning}")
                    }
                    println!("已导出 {}", output.display());
                }
                Err(e) => eprintln!("导出失败  {e}"),
            }
        }
        return Ok(true);
    }
    let Ok(c) = connection else { return Ok(true) };
    let Some(a) = index(&answer).and_then(|i| c.canvases().get(i)) else {
        return Ok(true);
    };
    let matches: Vec<_> = sessions
        .iter()
        .filter(|(_, m)| {
            SessionMatch::classify(m, a, None, c.process.pid) == SessionMatch::SamePath
        })
        .collect();
    let dir = if matches.is_empty() {
        new_session(root)?
    } else {
        println!("{}  [N] 新建录制", a.short_path);
        for (i, (dir, _)) in matches.iter().enumerate() {
            println!("  [{}] {}", i + 1, dir.display())
        }
        let choice = input("回车续录最新会话，或输入编号 / N 新建 / Q 返回")?;
        match choice.as_str() {
            "n" => new_session(root)?,
            "" => matches[0].0.clone(),
            _ => match index(&choice).and_then(|i| matches.get(i)) {
                Some(s) => s.0.clone(),
                None => return Ok(true),
            },
        }
    };
    PAUSE.store(false, Ordering::Relaxed);
    println!(
        "正在录制 {}  {}  按 Ctrl+C 暂停并保存",
        a.name,
        dir.display()
    );
    let result = recorder::record_cancellable(
        &c.reader(),
        a,
        &dir,
        prefs.recording.clone(),
        &PAUSE,
        |stats| {
            let t = stats.total_tracked_duration_ms / 1000;
            eprint!(
                "\r  {:02}:{:02}:{:02}   {} 次捕获   {:.2} MiB    ",
                t / 3600,
                t / 60 % 60,
                t % 60,
                stats.captures,
                stats.disk_bytes as f64 / 1048576.
            );
        },
    );
    eprintln!();
    match result {
        Ok(metrics) => {
            for warning in metrics.warnings {
                eprintln!("{warning}")
            }
            println!("已暂停并保存 {}", dir.display());
        }
        Err(e) => eprintln!("录制结束  {e}"),
    }
    Ok(true)
}

pub fn run() -> Result<(), String> {
    process::install_stop_handler(&PAUSE)?;
    let prefs = timelapse4sai2::config::Preferences::load().map_err(|e| e.to_string())?;
    let root = &prefs.directory;
    println!(
        "录制目录  {}",
        std::path::absolute(root)
            .map_err(|e| e.to_string())?
            .display()
    );
    while menu(&prefs).map_err(|e| e.to_string())? {}
    Ok(())
}
