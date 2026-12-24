#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    cell::RefCell, collections::HashSet, env, error::Error, fs, path::PathBuf, rc::Rc, sync::Arc,
    time::Duration,
};

use gpui::{AppContext, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions};
use mden_core::Document;
use mden_export::Format;
use mden_ui::{
    IconAssets, Session, Themes, WatchPaths, Workspace, bind_keys, default_window_size,
    minimum_window_size, session_path,
};

mod activation;
#[cfg(windows)]
mod console;
mod ipc;
mod perf;
mod watch;

use watch::FileEvent;

fn main() -> Result<(), Box<dyn Error>> {
    // A window attached to a terminal would close with it: only commands and errors use it.
    #[cfg(windows)]
    if env::args_os()
        .nth(1)
        .is_some_and(|argument| argument.as_encoded_bytes().starts_with(b"-"))
    {
        console::attach();
    }
    let result = run();
    #[cfg(windows)]
    if result.is_err() {
        console::attach();
    }
    result
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let path = match args.next() {
        None => None,
        Some(flag) if flag == "--help" || flag == "-h" => {
            println!(
                "Usage: mden [<file.md>|<folder>]\n       mden --outline <file.md>\n       mden --export-html <file.md> <output.html>"
            );
            #[cfg(feature = "pdf-export")]
            println!("       mden --export-pdf <file.md> <output.pdf>");
            return Ok(());
        }
        Some(flag) if flag == "--version" || flag == "-V" => {
            println!("{}", env!("CARGO_PKG_VERSION"));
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
        Some(flag) if flag == "--export-html" || flag == "--export-pdf" => {
            let format = if flag == "--export-html" {
                Format::Html
            } else {
                #[cfg(feature = "pdf-export")]
                {
                    Format::Pdf
                }
                #[cfg(not(feature = "pdf-export"))]
                {
                    return Err("PDF support requires the pdf-export feature".into());
                }
            };
            let source = args.next().ok_or("expected an input Markdown file")?;
            let destination = args.next().ok_or("expected an output file")?;
            if args.next().is_some() {
                return Err("expected one input and one output file".into());
            }
            let source = dunce::canonicalize(source)?;
            format.write(&load(source)?, &PathBuf::from(destination))?;
            return Ok(());
        }
        Some(flag) if flag == "--perf" || flag == "--perf-typing" || flag == "--perf-scroll" => {
            let scenario = match flag.to_str() {
                Some("--perf-typing") => perf::Scenario::Typing,
                Some("--perf-scroll") => perf::Scenario::Scroll,
                _ => perf::Scenario::Startup,
            };
            let path = args.next().ok_or("expected a Markdown file to measure")?;
            if args.next().is_some() {
                return Err("expected one Markdown file".into());
            }
            return launch(Some(path.into()), Themes::load()?, Instance::Perf(scenario));
        }
        Some(path) => {
            if args.next().is_some() {
                return Err("expected one Markdown file".into());
            }
            Some(PathBuf::from(path))
        }
    };
    let request = ipc::Request::new(
        path,
        if cfg!(target_os = "linux") {
            env::var("XDG_ACTIVATION_TOKEN").ok()
        } else {
            None
        },
    )?;
    let Some((ipc_lifetime, requests)) = ipc::start(&request)? else {
        return Ok(());
    };
    let themes = Themes::load()?;
    launch(
        request.path,
        themes,
        Instance::Single {
            requests,
            ipc_lifetime,
        },
    )
}

/// How the launched window relates to other MDen processes.
enum Instance {
    /// The single instance, which receives the paths opened by later launches and keeps the session.
    Single {
        requests: async_channel::Receiver<ipc::Request>,
        ipc_lifetime: ipc::Lifetime,
    },
    /// A measurement run, independent of the running instance and of the session.
    Perf(perf::Scenario),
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
    open_path: Option<PathBuf>,
    themes: Themes,
    instance: Instance,
) -> Result<(), Box<dyn Error>> {
    // glibc keeps the pages of released grammars mapped until asked; other allocators need
    // no call.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    mden_syntax::observe(|event| {
        if let mden_syntax::Event::Released = event {
            // SAFETY: malloc_trim only releases free pages and reads no caller memory.
            unsafe {
                libc::malloc_trim(0);
            }
        }
    });
    let perf = match instance {
        Instance::Perf(scenario) => Some(scenario),
        Instance::Single { .. } => None,
    };
    let (requests, ipc_lifetime) = match instance {
        Instance::Single {
            requests,
            ipc_lifetime,
        } => (requests, Some(ipc_lifetime)),
        // Dropping the sender closes the channel, so the request loop ends at once.
        Instance::Perf(_) => (async_channel::unbounded().1, None),
    };
    let session = perf.is_none().then(session_path).flatten().map(|path| {
        let restored = Session::restore(&path);
        (path, restored)
    });
    let result = Rc::new(RefCell::new(Ok(())));
    let launch_result = result.clone();
    let http = reqwest_client::ReqwestClient::proxy_user_agent_and_read_timeout(
        None,
        concat!("MDen/", env!("CARGO_PKG_VERSION")),
        Some(Duration::from_secs(10)),
    )?;
    let app = gpui_platform::application()
        .with_assets(IconAssets)
        .with_http_client(Arc::new(http));
    app.run(move |cx| {
        bind_keys(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = session
            .as_ref()
            .and_then(|(_, restored)| restored.as_ref().ok()?.window_bounds(cx))
            .unwrap_or_else(|| WindowBounds::centered(None, default_window_size(), cx));
        let display_id = cx
            .displays()
            .into_iter()
            .find(|display| display.bounds().contains(&bounds.get_bounds().center()))
            .map(|display| display.id());
        let options = WindowOptions {
            window_bounds: Some(bounds),
            display_id,
            window_min_size: Some(minimum_window_size()),
            titlebar: Some(TitlebarOptions {
                title: Some("MDen".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some("mden".into()),
            ..Default::default()
        };
        let (sender, events) = async_channel::unbounded();
        let (watch, watch_error): (Option<WatchPaths>, _) =
            match watch::FileWatch::new(sender.clone()) {
                Ok(mut watcher) => {
                    let (requests, pending) = async_channel::unbounded();
                    cx.background_spawn(async move {
                        let mut last_error = None;
                        while let Ok(request) = pending.recv().await {
                            let event = match watcher.set_paths(request) {
                                Ok(added) => {
                                    last_error = None;
                                    if !added {
                                        continue;
                                    }
                                    FileEvent::Recheck
                                }
                                Err(error) if last_error.as_ref() == Some(&error) => continue,
                                Err(error) => {
                                    last_error = Some(error.clone());
                                    FileEvent::Error(error)
                                }
                            };
                            if sender.send(event).await.is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    (
                        Some(Box::new(move |request| {
                            requests
                                .try_send(request)
                                .map_err(|error| error.to_string())
                        })),
                        None,
                    )
                }
                Err(error) => (None, Some(error.to_string())),
            };
        match cx.open_window(options, move |window, cx| {
            cx.new(move |cx| {
                let mut workspace = Workspace::new(None, None, themes, watch, window, cx);
                if let Some((path, restored)) = session {
                    workspace.restore_session(path, restored, window, cx);
                }
                if let Some(path) = open_path {
                    workspace.open_path(path, window, cx);
                }
                if let Some(error) = watch_error {
                    workspace.watch_failed(error, cx);
                }
                if let Some(scenario) = perf {
                    perf::run(scenario, window, cx.weak_entity());
                }
                workspace
            })
        }) {
            Ok(window) => {
                // The session is saved before the last window closes. Exiting here skips the
                // GPU teardown, which can block for seconds in some Vulkan drivers.
                let mut ipc_lifetime = ipc_lifetime;
                cx.on_app_quit(move |_| {
                    ipc_lifetime.take();
                    async { std::process::exit(0) }
                })
                .detach();
                cx.spawn(async move |cx| {
                    let activation = activation::Activation::default();
                    while let Ok(request) = requests.recv().await {
                        if window
                            .update(cx, |workspace, window, cx| {
                                if let Some(path) = request.path {
                                    workspace.open_path(path, window, cx);
                                }
                                activation.activate(window, request.token);
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                cx.spawn(async move |cx| {
                    while let Ok(first) = events.recv().await {
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                        let mut changed = Vec::new();
                        let mut modified = HashSet::new();
                        let mut recheck = false;
                        let mut error = None;
                        let queued = events.len();
                        for event in std::iter::once(first)
                            .chain(std::iter::from_fn(|| events.try_recv().ok()).take(queued))
                        {
                            match event {
                                FileEvent::Changed(paths) => changed.extend(paths),
                                FileEvent::Modified(paths) => modified.extend(paths),
                                FileEvent::Recheck => recheck = true,
                                FileEvent::Error(message) => error = Some(message),
                            }
                        }
                        let paths = cx
                            .background_spawn(
                                async move { watch::changed_paths(changed, modified) },
                            )
                            .await;
                        if window
                            .update(cx, |workspace, _, cx| {
                                if !paths.is_empty() {
                                    workspace.files_changed(paths, cx);
                                }
                                if recheck {
                                    workspace.recheck_disk(cx);
                                }
                                if let Some(error) = error {
                                    workspace.watch_failed(error, cx);
                                }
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
