use super::{Key, Preferences};
use ratatui::{
    prelude::*,
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
};
use timelapse4sai2::export::Quality;
use toml::Value;

pub(super) fn quality(q: Quality) -> &'static str {
    match q {
        Quality::Draft => "草稿",
        Quality::Balanced => "均衡",
        Quality::High => "高质量",
        Quality::Archival => "存档",
    }
}

enum Kind {
    Number(f64, f64, f64),
    Choices(&'static [(&'static str, &'static str)]),
    Toggle,
    Folder,
    Program,
}
use Kind::*;
struct Field(&'static str, &'static str, Kind, &'static str);
const FIELDS: &[Field] = &[
    Field(
        "directory",
        "录制目录",
        Folder,
        "按 → 选择文件夹，原有录制不会移动",
    ),
    Field(
        "recording.idle_delay_ms",
        "停笔延迟 ms",
        Number(0., 60000., 10.),
        "停止输入多久后捕获稳定画面",
    ),
    Field(
        "recording.min_capture_gap_ms",
        "最小间隔 ms",
        Number(1., 60000., 50.),
        "间隔越小，短笔画捕获越密集",
    ),
    Field(
        "recording.max_active_gap_ms",
        "持续绘画间隔 ms",
        Number(1., 60000., 100.),
        "持续输入时尝试捕获临时帧的间隔",
    ),
    Field(
        "recording.zstd_level",
        "Zstd 无损压缩",
        Number(-7., 22., 1.),
        "等级越高，通常更耗 CPU",
    ),
    Field(
        "recording.adaptive_xor",
        "自适应 XOR",
        Toggle,
        "新会话和优化副本使用 v2，旧版程序无法读取 v2",
    ),
    Field(
        "recording.cache_size_mb",
        "图块缓存 MiB",
        Number(1., 256., 1.),
        "原始图块预算 1–256 MiB，按需分配",
    ),
    Field(
        "recording.max_delta_depth",
        "最大差分层数",
        Number(1., 16., 1.),
        "1–16，层数越小，随机读取越快",
    ),
    Field(
        "recording.checkpoint_every_events",
        "检查点事件间隔",
        Number(0., 100000., 50.),
        "每隔多少个事件建立检查点，0 关闭此条件",
    ),
    Field(
        "recording.checkpoint_changed_ratio",
        "检查点变化比例 %",
        Number(0., 100., 5.),
        "变化图块达到此比例时建立检查点，0 关闭此条件",
    ),
    Field(
        "recording.no_input_watch",
        "仅定时捕获",
        Toggle,
        "开启后停止监听输入活动，采用持续绘画间隔",
    ),
    Field(
        "export.fps",
        "视频帧率 FPS",
        Number(1., 240., 1.),
        "每秒输出的视频帧数",
    ),
    Field(
        "export.pace",
        "播放速度 次/秒",
        Number(0.1, 1000., 1.),
        "每秒播放多少次画面变化，越大视频越短",
    ),
    Field(
        "export.quality",
        "视频画质",
        Choices(&[
            ("draft", "草稿"),
            ("balanced", "均衡"),
            ("high", "高质量"),
            ("archival", "存档"),
        ]),
        "仅影响导出编码",
    ),
    Field(
        "export.encoder",
        "视频编码器",
        Choices(&[("auto", "自动"), ("nvenc", "NVENC"), ("x264", "x264")]),
        "自动优先尝试 NVENC，失败回退 x264",
    ),
    Field(
        "export.size",
        "输出尺寸",
        Choices(&[
            ("auto", "原始尺寸"),
            ("720", "720"),
            ("1080", "1080"),
            ("1440", "1440"),
            ("2160", "2160"),
            ("50%", "50%"),
            ("100%", "100%"),
            ("200%", "200%"),
        ]),
        "最长边像素数，直接输入数字可设置缩放比例 1–400%",
    ),
    Field(
        "export.canvas_mode",
        "画布范围",
        Choices(&[("max", "历史最大"), ("initial", "初始尺寸")]),
        "初始尺寸可能裁掉后续扩展的部分",
    ),
    Field(
        "export.preview_end",
        "片头预览 秒",
        Number(0., 3600., 0.5),
        "开头展示成品的时间，0 关闭",
    ),
    Field(
        "export.hold_end",
        "片尾停留 秒",
        Number(0., 3600., 0.5),
        "末尾展示成品的时间，0 关闭",
    ),
    Field(
        "export.skip_provisional",
        "跳过临时帧",
        Toggle,
        "开启后仅导出稳定画面",
    ),
    Field(
        "launcher.mode",
        "启动方式",
        Choices(&[
            ("both", "SAI2 + TUI"),
            ("sai_only", "只开 SAI2"),
            ("ask", "每次询问"),
        ]),
        "下次使用启动器时生效",
    ),
    Field(
        "gui.theme",
        "GUI 主题",
        Choices(&[("System", "跟随系统"), ("Light", "浅色"), ("Dark", "深色")]),
        "下次打开图形界面时生效",
    ),
    Field(
        "gui.language",
        "GUI 语言",
        Choices(&[
            ("simplified_chinese", "简体中文"),
            ("english", "English"),
            ("japanese", "日本語"),
        ]),
        "下次打开图形界面时生效",
    ),
    Field(
        "gui.font_size",
        "GUI 字号",
        Number(8., 40., 0.5),
        "图形界面字号，范围 8–40",
    ),
    Field("launcher.sai", "SAI2 路径", Program, "按 → 选择 sai2.exe"),
];

fn gui_defaults() -> [(&'static str, Value); 3] {
    [
        ("theme", Value::String("System".into())),
        ("language", Value::String("simplified_chinese".into())),
        ("font_size", Value::Float(14.5)),
    ]
}
pub(super) struct Editor {
    values: Value,
    list: ListState,
    input: String,
    untouched: Vec<&'static str>,
}
impl Editor {
    pub fn new(cfg: &Preferences) -> Result<Self, String> {
        let mut draft = cfg.clone();
        let mut untouched = Vec::new();
        for (k, v) in gui_defaults() {
            if !draft.gui.contains_key(k) {
                untouched.push(k);
                draft.gui.insert(k.to_owned(), v);
            }
        }
        Ok(Self {
            untouched,
            values: Value::try_from(draft).map_err(|e| e.to_string())?,
            list: ListState::default().with_selected(Some(0)),
            input: String::new(),
        })
    }
    fn index(&self) -> usize {
        self.list.selected().unwrap_or(0)
    }
    fn field(&self) -> &'static Field {
        &FIELDS[self.index()]
    }
    fn value(&self, key: &str) -> &Value {
        key.split('.').fold(&self.values, |v, k| &v[k])
    }
    fn set(&mut self, v: Value) {
        let key = self.field().0;
        if let Some(k) = key.strip_prefix("gui.") {
            self.untouched.retain(|&name| name != k);
        }
        *key.split('.').fold(&mut self.values, |v, k| &mut v[k]) = v;
    }
    fn commit_number(&mut self) -> Result<(), String> {
        if self.input.is_empty() {
            return Ok(());
        }
        let value = if self.field().0 == "export.size" {
            let n = self
                .input
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=400).contains(n))
                .ok_or("请输入 1–400 的整数百分比")?;
            Value::String(format!("{n}%"))
        } else if let Number(min, max, _) = self.field().2 {
            let n = self
                .input
                .parse::<f64>()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| format!("请输入 {min} 到 {max} 之间的数值"))?;
            if self.value(self.field().0).is_integer() {
                if n.fract() != 0. {
                    return Err("请输入整数".into());
                }
                Value::Integer(n as i64)
            } else {
                Value::Float(n)
            }
        } else {
            return Ok(());
        };
        self.set(value);
        self.input.clear();
        Ok(())
    }
    pub fn preferences(&mut self) -> Result<Preferences, String> {
        self.commit_number()?;
        let mut cfg: Preferences = self
            .values
            .clone()
            .try_into()
            .map_err(|e: toml::de::Error| e.to_string())?;
        for &k in &self.untouched {
            cfg.gui.remove(k);
        }
        cfg.validate().map_err(|e| e.to_string())?;
        Ok(cfg)
    }
    pub fn input(&mut self, key: Key) -> Result<(), String> {
        let field = self.field();
        match key {
            Key::Up | Key::Down => {
                self.commit_number()?;
                let next = self
                    .index()
                    .saturating_add_signed(if key == Key::Up { -1 } else { 1 })
                    .min(FIELDS.len() - 1);
                self.list.select(Some(next));
            }
            Key::Char(c @ ('0'..='9' | '.' | '-'))
                if matches!(field.2, Number(..)) || field.0 == "export.size" =>
            {
                if self.input.len() < 12 {
                    self.input.push(c)
                }
            }
            Key::Backspace => {
                self.input.pop();
            }
            Key::Left | Key::Right | Key::Char(' ') => {
                self.commit_number()?;
                let dir = if key == Key::Left { -1 } else { 1 };
                let old = self.value(field.0);
                let new = match field.2 {
                    Number(min, max, step) => {
                        let n = old
                            .as_float()
                            .unwrap_or_else(|| old.as_integer().unwrap() as f64);
                        let n = (n + step * dir as f64).clamp(min, max);
                        if old.is_integer() {
                            Value::Integer(n as i64)
                        } else {
                            Value::Float(n)
                        }
                    }
                    Toggle => Value::Boolean(!old.as_bool().unwrap()),
                    Choices(items) => {
                        let i = items
                            .iter()
                            .position(|(k, _)| Some(*k) == old.as_str())
                            .unwrap_or(0);
                        Value::String(
                            items[(i as isize + dir).rem_euclid(items.len() as isize) as usize]
                                .0
                                .into(),
                        )
                    }
                    Folder | Program => {
                        let picker = rfd::FileDialog::new();
                        let path = if matches!(field.2, Folder) {
                            picker.set_directory(old.as_str().unwrap()).pick_folder()
                        } else {
                            picker.add_filter("SAI2", &["exe"]).pick_file()
                        };
                        let Some(path) = path else { return Ok(()) };
                        if matches!(field.2, Program)
                            && !path
                                .file_name()
                                .is_some_and(|n| n.eq_ignore_ascii_case("sai2.exe"))
                        {
                            return Err("请选择 sai2.exe".into());
                        }
                        Value::String(path.to_string_lossy().into_owned())
                    }
                };
                self.set(new);
            }
            _ => {}
        }
        Ok(())
    }
    fn label(&self, i: usize) -> String {
        if i == self.index() && !self.input.is_empty() {
            return format!("{}▏", self.input);
        }
        let field = &FIELDS[i];
        if field
            .0
            .strip_prefix("gui.")
            .is_some_and(|k| self.untouched.contains(&k))
        {
            return "沿用 GUI 设置".into();
        }
        let v = self.value(field.0);
        if matches!(field.2, Program) && v.as_str() == Some("") {
            return "自动检测".into();
        }
        match field.2 {
            Toggle => if v.as_bool() == Some(true) {
                "开"
            } else {
                "关"
            }
            .into(),
            Choices(items) => items
                .iter()
                .find(|(k, _)| Some(*k) == v.as_str())
                .map(|p| p.1)
                .unwrap_or_else(|| v.as_str().unwrap_or("无效值"))
                .into(),
            _ => v
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string()),
        }
    }
    pub fn draw(&mut self, f: &mut Frame, message: &str) {
        let [title, body, help, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(4),
            Constraint::Length(2),
            Constraint::Length(2),
        ])
        .areas(f.area());
        let group = match self.field().0.split('.').next() {
            Some("export") => "导出",
            Some("launcher") => "启动器",
            Some("gui") => "界面",
            _ => "录制",
        };
        f.render_widget(
            Line::from(format!(
                " 共享设置   /   {group}     {} / {} ",
                self.index() + 1,
                FIELDS.len()
            ))
            .black()
            .on_cyan()
            .bold(),
            title,
        );
        let rows = FIELDS
            .iter()
            .enumerate()
            .map(|(i, field)| {
                let group = match field.0.split('.').next() {
                    Some("export") => "导出",
                    Some("launcher") => "启动",
                    Some("gui") => "界面",
                    _ => "录制",
                };
                let mut name = Line::from(vec![format!("{group}  ").dark_gray(), field.1.into()]);
                let pad = 26usize.saturating_sub(name.width()).max(1);
                name.spans.push(" ".repeat(pad).into());
                name.spans.push(self.label(i).cyan());
                ListItem::new(name)
            })
            .collect::<Vec<_>>();
        f.render_stateful_widget(
            List::new(rows)
                .block(Block::bordered())
                .highlight_symbol("› ")
                .highlight_style(Style::new().bg(Color::Rgb(29, 58, 74)).bold()),
            body,
            &mut self.list,
        );
        let hint = if !message.is_empty() {
            message.to_owned()
        } else if matches!(self.field().2, Folder | Program) {
            format!("{}\n{}", self.field().3, self.label(self.index()))
        } else {
            self.field().3.to_owned()
        };
        f.render_widget(
            Paragraph::new(hint).yellow().wrap(Wrap { trim: true }),
            help,
        );
        f.render_widget(
            Paragraph::new("↑↓ 选择   ←→ 调整   数字输入\nEnter 保存   Esc 放弃").cyan(),
            keys,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fields_render_and_numeric_input_is_validated() {
        let cfg = Preferences::default();
        let mut editor = Editor::new(&cfg).unwrap();
        for i in 0..FIELDS.len() {
            assert!(!editor.label(i).is_empty());
        }
        assert_eq!(editor.preferences().unwrap(), cfg);
        editor
            .list
            .select(FIELDS.iter().position(|f| f.0 == "export.fps"));
        editor.input(Key::Char('0')).unwrap();
        assert!(editor.preferences().is_err());
        editor.input(Key::Backspace).unwrap();
        editor.input(Key::Char('6')).unwrap();
        editor.input(Key::Char('0')).unwrap();
        assert_eq!(editor.preferences().unwrap().export.fps, 60);
    }
}
