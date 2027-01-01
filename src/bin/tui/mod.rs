use super::interactive;
use crossterm::event::{self, Event, KeyCode as Key, KeyEventKind, KeyModifiers};
use ratatui::widgets::ListState;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
use timelapse4sai2::{
    connection::Connection,
    export,
    recorder::{self, matching::SessionMatch, storage::Manifest},
    sai::canvas::Canvas,
};

mod settings;
use timelapse4sai2::config::Preferences;
mod ui;

enum Stop {
    Record(Arc<AtomicBool>),
    Export(export::Cancellation),
    Optimize(Arc<AtomicBool>, PathBuf),
}
struct Job {
    stop: Stop,
    status: Arc<Mutex<String>>,
    worker: Option<JoinHandle<Result<String, String>>>,
}
impl Job {
    fn cancel(&self) {
        match &self.stop {
            Stop::Record(flag) | Stop::Optimize(flag, _) => flag.store(true, Ordering::Relaxed),
            Stop::Export(token) => token.cancel(),
        }
    }
    fn finish(&mut self) -> Result<String, String> {
        self.worker
            .take()
            .expect("worker joined once")
            .join()
            .map_err(|_| "后台任务异常退出，请校验会话".to_owned())?
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.cancel();
            let _ = self.finish();
        }
    }
}
fn stats(ms: u64, n: u64, bytes: u64) -> String {
    let t = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}   {n} 次捕获   {:.2} MiB",
        t / 3600,
        t / 60 % 60,
        t % 60,
        bytes as f64 / 1048576.
    )
}
struct Session {
    path: PathBuf,
    manifest: Manifest,
    summary: String,
}
#[derive(Default)]
struct App {
    prefs: Preferences,
    editor: Option<settings::Editor>,
    pid: u32,
    canvases: Vec<Canvas>,
    sessions: Vec<Session>,
    history: bool,
    lists: [ListState; 2],
    job: Option<Job>,
    message: String,
    connection: String,
    export_menu: bool,
}
impl App {
    fn refresh(&mut self) {
        let previous = self.canvases.get(self.index(false)).cloned();
        let old_pid = self.pid;
        let selected = self.sessions.get(self.index(true)).map(|s| s.path.clone());
        self.canvases.clear();
        match Connection::discover(None) {
            Ok(c) => {
                self.pid = c.process.pid;
                self.canvases = c.canvases;
                self.connection = format!("已连接   PID {}", self.pid);
            }
            Err(e) => self.connection = format!("未连接  {e}"),
        }
        let rows = interactive::history(&self.prefs.directory, |w| self.message = w)
            .unwrap_or_else(|e| {
                self.message = e.to_string();
                vec![]
            });
        self.sessions = rows
            .into_iter()
            .map(|(path, manifest)| {
                let summary = std::fs::read(path.join("stats.json"))
                    .ok()
                    .and_then(|b| {
                        serde_json::from_slice::<recorder::storage::SessionStats>(&b).ok()
                    })
                    .map(|s| {
                        stats(
                            s.tracked_duration_ms,
                            s.captures,
                            recorder::storage::disk_bytes(&path).unwrap_or_default(),
                        )
                    })
                    .unwrap_or_default();
                Session {
                    path,
                    manifest,
                    summary,
                }
            })
            .collect();
        self.lists[0].select(
            self.canvases
                .iter()
                .position(|a| {
                    self.pid == old_pid
                        && previous.as_ref().is_some_and(|p| p.same_live_identity(a))
                })
                .or((!self.canvases.is_empty()).then_some(0)),
        );
        self.lists[1].select(
            self.sessions
                .iter()
                .position(|s| Some(&s.path) == selected.as_ref())
                .or((!self.sessions.is_empty()).then_some(0)),
        );
    }
    fn index(&self, h: bool) -> usize {
        self.lists[h as usize].selected().unwrap_or(0)
    }
    fn move_by(&mut self, step: isize) {
        let n = if self.history {
            self.sessions.len()
        } else {
            self.canvases.len()
        };
        if n > 0 {
            let i = self
                .index(self.history)
                .saturating_add_signed(step)
                .min(n - 1);
            self.lists[self.history as usize].select(Some(i));
        }
    }
    fn latest(&self, a: &Canvas) -> Option<&Session> {
        self.sessions.iter().find(|s| {
            SessionMatch::classify(&s.manifest, a, None, self.pid) == SessionMatch::SamePath
        })
    }
    fn record(&mut self, new: bool) -> Result<(), String> {
        let (a, dir) = if self.history {
            let s = self.sessions.get(self.index(true)).ok_or("没有历史会话")?;
            let mut matches = self.canvases.iter().filter(|a| {
                SessionMatch::classify(&s.manifest, a, None, self.pid) == SessionMatch::SamePath
            });
            let a = matches.next().ok_or("请在 SAI2 打开对应文件并按 R 刷新")?;
            if matches.next().is_some() {
                return Err("多个画布路径相同，无法确定续录对象".into());
            }
            (a, Some(s.path.clone()))
        } else {
            let a = self
                .canvases
                .get(self.index(false))
                .ok_or("请先打开画布并按 R 刷新")?;
            (
                a,
                if new {
                    None
                } else {
                    self.latest(a).map(|s| s.path.clone())
                },
            )
        };
        let pid = self.pid;
        let canvas = a.clone();
        let flag = Arc::new(AtomicBool::new(false));
        let cancel = flag.clone();
        let status = Arc::new(Mutex::new(format!("连接中  {}", canvas.name)));
        let state = status.clone();
        let root = self.prefs.directory.clone();
        let config = self.prefs.recording.clone();
        let worker = thread::spawn(move || {
            let c = Connection::discover(Some(pid))?;
            if !c
                .canvases
                .iter()
                .any(|a| a.same_live_identity(&canvas) && a.short_path == canvas.short_path)
            {
                return Err("画布已变化，请按 R 刷新".into());
            }
            let path = match dir {
                Some(p) => p,
                None => interactive::new_session(&root).map_err(|e| e.to_string())?,
            };
            let name = canvas.name.clone();
            let m = recorder::record_cancellable(
                &c.reader(),
                &canvas,
                &path,
                config,
                &cancel,
                move |s| {
                    *state.lock().unwrap() = format!(
                        "{}   {name}",
                        stats(s.total_tracked_duration_ms, s.captures, s.disk_bytes)
                    );
                },
            )?;
            Ok(format!(
                "已保存  {}  {}",
                path.display(),
                m.warnings.join(" ")
            ))
        });
        self.job = Some(Job {
            stop: Stop::Record(flag),
            status,
            worker: Some(worker),
        });
        Ok(())
    }
    fn export(&mut self) -> Result<(), String> {
        let dir = self
            .sessions
            .get(self.index(true))
            .ok_or("没有可导出的会话")?
            .path
            .clone();
        let options = self.prefs.export.clone();
        let token = export::Cancellation::default();
        let cancel = token.clone();
        let status = Arc::new(Mutex::new("准备编码".into()));
        let state = status.clone();
        let worker = thread::spawn(move || {
            let out = dir.join(format!("export-{}.mp4", recorder::timestamp()));
            match export::run_cancellable(&dir, &out, options, &cancel, |n, total| {
                *state.lock().unwrap() = format!("{n} / {total} 帧")
            })? {
                Some(r) => Ok(format!(
                    "已导出  {}  {}",
                    out.display(),
                    r.warnings.join(" ")
                )),
                None => Ok("已取消导出".into()),
            }
        });
        self.job = Some(Job {
            stop: Stop::Export(token),
            status,
            worker: Some(worker),
        });
        Ok(())
    }
    fn optimize(&mut self) -> Result<(), String> {
        let src = self
            .sessions
            .get(self.index(true))
            .ok_or("没有可优化的会话")?
            .path
            .clone();
        let dst = self
            .prefs
            .directory
            .join(format!("optimized-{}", recorder::timestamp()));
        let mut config = self.prefs.recording.clone();
        config.adaptive_xor = true;
        let output = dst.clone();
        let flag = Arc::new(AtomicBool::new(false));
        let cancel = flag.clone();
        let status = Arc::new(Mutex::new("正在检查源会话".into()));
        let state = status.clone();
        let worker = thread::spawn(move || {
            let (before, after) =
                recorder::storage::optimize(&src, &dst, &config, &cancel, |n, total| {
                    *state.lock().unwrap() = format!("压缩并校验  {}%", 100 * n / total.max(1));
                })?;
            Ok(format!(
                "已验证副本 {:.2} → {:.2} MiB，原件保留。新副本将优先续录  {}",
                before as f64 / 1048576.,
                after as f64 / 1048576.,
                dst.display()
            ))
        });
        self.job = Some(Job {
            stop: Stop::Optimize(flag, output),
            status,
            worker: Some(worker),
        });
        Ok(())
    }
    fn action(&mut self, key: Key) -> Result<(), String> {
        if let Some(editor) = &mut self.editor {
            match key {
                Key::Esc => self.editor = None,
                Key::Enter => {
                    let prefs = editor.preferences()?;
                    self.prefs = prefs.save_changes(&self.prefs).map_err(|e| e.to_string())?;
                    self.editor = None;
                    self.message = "设置已保存，下一次录制或导出时生效".into();
                    self.refresh();
                }
                _ => editor.input(key)?,
            }
            return Ok(());
        }
        if self.export_menu {
            match key {
                Key::Esc => self.export_menu = false,
                Key::Char('f' | 'g') => {
                    let mut next = self.prefs.clone();
                    if key == Key::Char('f') {
                        next.export.fps = if next.export.fps == 30 { 60 } else { 30 };
                    } else {
                        next.export.quality = if next.export.quality == export::Quality::Balanced {
                            export::Quality::High
                        } else {
                            export::Quality::Balanced
                        };
                    }
                    self.prefs = next.save_changes(&self.prefs).map_err(|e| e.to_string())?;
                }
                Key::Enter => {
                    self.export_menu = false;
                    self.export()?
                }
                _ => {}
            }
            return Ok(());
        }
        match key {
            Key::Char('s') => {
                if self.job.is_some() {
                    return Err("请先暂停录制或等待导出结束".into());
                }
                self.prefs = Preferences::load().map_err(|e| e.to_string())?;
                self.refresh();
                self.editor = Some(settings::Editor::new(&self.prefs)?);
            }
            Key::Tab => self.history = !self.history,
            Key::Up => self.move_by(-1),
            Key::Down => self.move_by(1),
            Key::Char('r') => {
                if self.job.is_none() {
                    self.prefs = Preferences::load().map_err(|e| format!("读取配置失败  {e}"))?;
                }
                self.refresh();
            }
            Key::Char('d') => {
                if self.job.is_some() {
                    return Err("请先暂停录制或等待导出结束".into());
                }
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("选择录制根目录（包含各会话的文件夹）")
                    .set_directory(&self.prefs.directory)
                    .pick_folder()
                {
                    let mut next = self.prefs.clone();
                    next.directory = dir;
                    self.prefs = next
                        .save_changes(&self.prefs)
                        .map_err(|e| format!("目录未更改  {e}"))?;
                    self.message = format!("已保存录制目录  {}", self.prefs.directory.display());
                    self.refresh();
                } else {
                    self.message = "未选择文件夹，目录保持不变".into();
                }
            }
            Key::Enter if self.job.is_none() => self.record(false)?,
            Key::Enter | Key::Char(' ') => {
                let Some(job) = &self.job else { return Ok(()) };
                if !matches!(
                    (key, &job.stop),
                    (Key::Enter, Stop::Record(_))
                        | (Key::Char(' '), Stop::Export(_) | Stop::Optimize(..))
                ) {
                    return Ok(());
                }
                job.cancel();
                self.message = "正在结束任务…".into();
            }
            Key::Char('n') if !self.history && self.job.is_none() => self.record(true)?,
            Key::Char('o') if self.history && self.job.is_none() => self.optimize()?,
            Key::Char('e') if self.job.is_none() => {
                if !self.history {
                    self.history = true;
                    return Ok(());
                }
                if self.sessions.is_empty() {
                    return Err("没有可导出的会话".into());
                }
                self.export_menu = true;
            }
            _ => {}
        }
        Ok(())
    }
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal) -> std::io::Result<()> {
    let mut app = App {
        prefs: Preferences::load()?,
        ..Default::default()
    };
    app.refresh();
    // SAI may still be restoring documents after a launcher start.
    let mut retries = if std::env::var_os("TIMELAPSE_SAI_STARTING").is_some() {
        15
    } else {
        0
    };
    loop {
        if app
            .job
            .as_ref()
            .is_some_and(|j| j.worker.as_ref().unwrap().is_finished())
        {
            let mut job = app.job.take().unwrap();
            let result = job.finish();
            let optimized = result.is_ok();
            app.message = result.unwrap_or_else(|e| format!("操作失败  {e}"));
            app.refresh();
            if optimized && let Stop::Optimize(_, path) = &job.stop {
                app.lists[1].select(app.sessions.iter().position(|s| s.path == *path));
            }
        }
        terminal.draw(|f| ui::draw(f, &mut app))?;
        if retries > 0 && app.canvases.is_empty() && app.job.is_none() {
            if !event::poll(std::time::Duration::from_secs(1))? {
                retries -= 1;
                app.refresh();
                continue;
            }
        } else {
            retries = 0;
        }
        if app.job.is_some() && !event::poll(std::time::Duration::from_millis(500))? {
            continue;
        }
        match event::read()? {
            Event::Key(k) if k.kind == KeyEventKind::Press => {
                retries = 0;
                let key = match k.code {
                    Key::Char(c) => Key::Char(c.to_ascii_lowercase()),
                    other => other,
                };
                if key == Key::Char('q')
                    || (key == Key::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL))
                {
                    if let Some(mut job) = app.job.take() {
                        job.cancel();
                        app.message = "正在安全结束任务，请稍候…".into();
                        terminal.draw(|f| ui::draw(f, &mut app))?;
                        job.finish().map_err(std::io::Error::other)?;
                    }
                    break;
                }
                let size = terminal.size()?;
                if size.width < 38 || size.height < 12 {
                    continue;
                }
                app.message.clear();
                if let Err(e) = app.action(key) {
                    app.message = e
                }
            }
            _ => {}
        }
    }
    Ok(())
}
pub fn run() -> Result<(), String> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("TUI 需要交互式终端".into());
    }
    let mut terminal = ratatui::try_init().map_err(|e| e.to_string())?;
    let result = event_loop(&mut terminal);
    result
        .and(ratatui::try_restore())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enter_controls_recording_and_space_is_ignored() {
        let mut app = App::default();
        assert!(app.action(Key::Char(' ')).is_ok());
        assert!(app.action(Key::Enter).is_err()); // no canvas
        let flag = Arc::new(AtomicBool::new(false));
        app.job = Some(Job {
            stop: Stop::Record(flag.clone()),
            status: Default::default(),
            worker: None,
        });
        app.action(Key::Char(' ')).unwrap();
        assert!(!flag.load(Ordering::Relaxed));
        app.action(Key::Enter).unwrap();
        assert!(flag.load(Ordering::Relaxed));
    }

    #[test]
    fn navigation_clamps_and_keeps_tab_selection() {
        let mut app = App::default();
        for i in 0..3 {
            app.canvases.push(Canvas {
                address: i,
                id: None,
                width: 1,
                height: 1,
                name: "测试".into(),
                short_path: String::new(),
            });
        }
        for _ in 0..5 {
            app.action(Key::Down).unwrap()
        }
        app.action(Key::Tab).unwrap();
        app.action(Key::Up).unwrap();
        assert!(app.action(Key::Char('e')).is_err());
        assert!(!app.export_menu);
        app.action(Key::Tab).unwrap();
        assert_eq!(app.index(false), 2);
    }

    #[test]
    fn renders_small_and_normal_terminals() {
        for (width, height) in [(10, 4), (38, 12), (100, 28)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            let mut app = App::default();
            terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
            app.action(Key::Tab).unwrap();
            terminal.draw(|f| ui::draw(f, &mut app)).unwrap();
        }
    }

    #[test]
    fn dropping_active_recording_cancels_and_joins() {
        let flag = Arc::new(AtomicBool::new(false));
        let cancel = flag.clone();
        let worker = thread::spawn(move || {
            for _ in 0..100 {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(5));
            }
            Ok(String::new())
        });
        drop(Job {
            stop: Stop::Record(flag.clone()),
            status: Default::default(),
            worker: Some(worker),
        });
        assert!(flag.load(Ordering::Relaxed));
        assert_eq!(Arc::strong_count(&flag), 1);
    }
}
