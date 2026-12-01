use std::{cell::RefCell, env, error::Error, fs, path::PathBuf, rc::Rc};

use gpui::{
    AppContext, Bounds, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, px, size,
};
use mden_core::Document;
use mden_ui::{Themes, WatchPaths, Workspace, bind_keys};

mod watch;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let (document, folder) = match args.next() {
        None => (None, None),
        Some(flag) if flag == "--help" || flag == "-h" => {
            println!("Usage: mden [<file.md>|<folder>]\n       mden --outline <file.md>");
            return Ok(());
        }
        Some(flag) if flag == "--outline" => {
            let path = args.next().ok_or("expected --outline <file.md>")?;
            if args.next().is_some() {
                return Err("expected one Markdown file".into());
            }
            print_outline(&load(path.into())?);
            return Ok(());
        }
        Some(path) => {
            if args.next().is_some() {
                return Err("expected one Markdown file".into());
            }
            let path = PathBuf::from(path);
            if path.is_dir() {
                (None, Some(path))
            } else {
                (Some(load(path)?), None)
            }
        }
    };
    let themes = Themes::load()?;
    launch(document, folder, themes)
}

fn load(path: PathBuf) -> std::io::Result<Document> {
    let source = fs::read_to_string(&path)?;
    Ok(Document::new(&source, Some(path)))
}

fn print_outline(document: &Document) {
    for heading in &document.ast().outline {
        println!(
            "{}\t{} {}",
            heading.line + 1,
            "#".repeat(heading.level.into()),
            heading.title
        );
    }
}

fn launch(
    document: Option<Document>,
    folder: Option<PathBuf>,
    themes: Themes,
) -> Result<(), Box<dyn Error>> {
    let result = Rc::new(RefCell::new(Ok(())));
    let launch_result = result.clone();
    gpui_platform::application().run(move |cx| {
        bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1000.), px(750.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(420.), px(320.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Mden".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("mden".into()),
            ..Default::default()
        };
        let (sender, events) = async_channel::unbounded();
        let (watch, watch_error): (Option<WatchPaths>, _) = match watch::FileWatch::new(sender) {
            Ok(mut watch) => (Some(Box::new(move |paths| watch.set_paths(paths))), None),
            Err(error) => (None, Some(error.to_string())),
        };
        match cx.open_window(options, move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(document, folder, themes, watch, window, cx);
                if let Some(error) = watch_error {
                    workspace.watch_failed(error, cx);
                }
                workspace
            })
        }) {
            Ok(window) => {
                cx.spawn(async move |cx| {
                    while let Ok(event) = events.recv().await {
                        if window
                            .update(cx, |workspace, _, cx| match event {
                                Ok(paths) => workspace.files_changed(paths, cx),
                                Err(error) => workspace.watch_failed(error, cx),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => {
                *launch_result.borrow_mut() = Err(error.into());
                cx.quit();
            }
        }
    });
    result.replace(Ok(()))
}
