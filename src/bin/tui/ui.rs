use super::{App, Stop};
use ratatui::{
    prelude::*,
    widgets::{Block, List, ListItem, Paragraph, Wrap},
};

pub(super) fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    if area.height < 12 || area.width < 38 {
        f.render_widget(Paragraph::new("请放大终端至 38×12 以上\nQ 安全退出"), area);
        return;
    }
    if let Some(editor) = &mut app.editor {
        return editor.draw(f, &app.message);
    }
    let [head, status, tabs, body, detail, hints] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(3),
        Constraint::Length(3),
    ])
    .areas(area);
    f.render_widget(
        Line::from(vec![
            " timelapse4sai2 ".black().on_cyan().bold(),
            format!("  SAI2  {}", app.connection).cyan(),
        ]),
        head,
    );
    let line = if let Some(job) = &app.job {
        let label = match job.stop {
            Stop::Record(_) => " ● 录制中 ".red(),
            Stop::Optimize(..) => " ◇ 优化中 ".yellow(),
            Stop::Export(_) => " ◇ 导出中 ".yellow(),
        };
        Line::from(vec![
            label.bold(),
            job.status.lock().unwrap().clone().into(),
        ])
    } else {
        Line::from(format!(" [D] 录制目录  {}", app.prefs.directory.display()).cyan())
    };
    f.render_widget(line, status);
    let tab = |text: String, on: bool| {
        if on {
            text.black().on_cyan().bold()
        } else {
            text.dark_gray()
        }
    };
    f.render_widget(
        Line::from(vec![
            tab(format!(" 画布 {} ", app.canvases.len()), !app.history),
            tab(format!(" 历史 {} ", app.sessions.len()), app.history),
        ]),
        tabs,
    );
    let items: Vec<ListItem> = if app.history {
        app.sessions
            .iter()
            .map(|s| {
                ListItem::new(Line::from(vec![
                    format!(
                        "v{}  {}",
                        s.manifest.format_version,
                        s.manifest.effective_canvas_name()
                    )
                    .bold(),
                    format!("   {}", s.summary).dark_gray(),
                ]))
            })
            .collect()
    } else {
        app.canvases
            .iter()
            .map(|a| {
                ListItem::new(Line::from(vec![
                    a.name.clone().bold(),
                    format!("   {} × {}  ", a.width, a.height).dark_gray(),
                    if app.latest(a).is_some() {
                        "可续录".green()
                    } else {
                        "新会话".cyan()
                    },
                ]))
            })
            .collect()
    };
    let block = Block::bordered().border_style(Style::new().dark_gray());
    if items.is_empty() {
        f.render_widget(
            Paragraph::new(if app.history {
                " 暂无历史会话"
            } else {
                " 打开 SAI2 画布后，按 R 刷新   S 设置"
            })
            .block(block),
            body,
        )
    } else {
        let list = List::new(items)
            .block(block)
            .highlight_symbol(" › ")
            .highlight_style(
                Style::new()
                    .bg(Color::Rgb(29, 58, 74))
                    .fg(Color::White)
                    .bold(),
            );
        f.render_stateful_widget(list, body, &mut app.lists[app.history as usize]);
    }
    let text = if !app.message.is_empty() {
        app.message.clone()
    } else if app.export_menu {
        format!(
            " 导出 MP4   [F] {} FPS   [G] {}\n {}",
            app.prefs.export.fps,
            super::settings::quality(app.prefs.export.quality),
            app.sessions[app.index(true)].path.display()
        )
    } else if app.history {
        app.sessions
            .get(app.index(true))
            .map(|s| {
                format!(
                    " {}\n {}   {}",
                    s.path.display(),
                    s.summary,
                    s.manifest.effective_canvas_path()
                )
            })
            .unwrap_or_default()
    } else {
        app.canvases
            .get(app.index(false))
            .map(|a| {
                format!(
                    " {}\n {}",
                    a.short_path,
                    app.latest(a)
                        .map(|s| format!(
                            "续录 v{}  {}   {}",
                            s.manifest.format_version,
                            s.path.display(),
                            s.summary
                        ))
                        .unwrap_or_else(|| "将建立新会话".into())
                )
            })
            .unwrap_or_default()
    };
    f.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: true }).yellow(),
        detail,
    );
    let help = if app.export_menu {
        "Enter 开始导出    Esc 返回"
    } else if let Some(job) = &app.job {
        match job.stop {
            Stop::Record(_) => "Enter 暂停并保存",
            Stop::Optimize(..) => "Space 取消优化",
            Stop::Export(_) => "Space 取消导出",
        }
    } else if app.history {
        "Enter 续录  E 导出  O 优化副本"
    } else {
        "Enter 录制或续录    N 新建"
    };
    f.render_widget(
        Paragraph::new(format!(
            "{help}    Q 安全退出\n↑↓ 选择    Tab 画布 / 历史    R 刷新   S 设置"
        ))
        .wrap(Wrap { trim: true })
        .cyan(),
        hints,
    );
}
