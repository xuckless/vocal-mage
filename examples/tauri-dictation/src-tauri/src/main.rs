#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::ipc::{Channel, InvokeBody, Request};
use tauri::{AppHandle, Manager, RunEvent, State};
use vocal_mage::catalogue::{self, Job};
use vocal_mage::{Event, ListenOptions, Model, Session, Warning, Word};
use vocal_mage_fetch::FetchOptions;

// Everything the library is told. It has no defaults and reads no environment variables.
/// The model folder, inside the app's own data folder.
const CACHE_FOLDER: &str = "models";
/// `Some("http://host:port")`, or `None` to connect directly.
const PROXY: Option<&str> = None;
const THREADS: usize = 4;
/// Names and terms to favour. Must stay empty for a model that takes none.
const CONTEXT: &[&str] = &[];

#[derive(Default)]
struct App {
    /// The last model loaded, kept so that starting again is instant.
    model: Mutex<Option<Model>>,
    /// The session being fed by the microphone.
    session: Mutex<Option<Arc<Session>>>,
}

impl App {
    fn close(&self) {
        if let Some(session) = self.session.lock().unwrap().take() {
            // Cancel is never rejected.
            let _ = session.cancel();
        }
        // Locked only while a download or load is under way; quitting must not wait for that.
        if let Ok(mut model) = self.model.try_lock() {
            drop(model.take());
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum UiEvent {
    Progress { done: u64, total: u64 },
    Loading,
    Partial { text: String },
    Commit { text: String },
    Warning { message: String },
    Done,
    Error { message: String },
}

#[derive(Serialize)]
struct Choice {
    id: &'static str,
    name: &'static str,
    languages: &'static [String],
}

fn text(words: &[Word]) -> String {
    words.iter().map(|w| if w.join { w.text.clone() } else { format!(" {}", w.text) }).collect()
}

fn warning(warning: Warning) -> UiEvent {
    UiEvent::Warning { message: format!("{:?}: {}", warning.code, warning.message) }
}

/// Download what is missing and return the model's folder. The only step that uses the network.
fn fetch(options: &FetchOptions, events: &Channel<UiEvent>) -> vocal_mage::Result<PathBuf> {
    let download = vocal_mage_fetch::fetch(options)?;
    for event in download.events() {
        let event = match event {
            Event::Progress { done, total } => UiEvent::Progress { done, total },
            Event::Warning(w) => warning(w),
            Event::Error(error) => return Err(error),
            _ => continue,
        };
        // Fails only when the window is gone.
        let _ = events.send(event);
    }
    drop(download);
    vocal_mage_fetch::model_dir(options)
}

#[tauri::command]
fn models() -> Vec<Choice> {
    catalogue::models()
        .iter()
        .filter(|m| m.job == Job::Listen)
        .map(|m| Choice { id: &m.id, name: &m.name, languages: &m.languages })
        .collect()
}

// `async` keeps the download and load off the UI thread.
#[tauri::command(async)]
fn start(
    handle: AppHandle,
    app: State<App>,
    model: String,
    language: String,
    sample_rate: u32,
    events: Channel<UiEvent>,
) -> Result<(), String> {
    let mut cached = app.model.lock().unwrap();
    let loaded = match cached.as_ref().filter(|m| m.info().id == model) {
        Some(loaded) => loaded.clone(),
        None => {
            let options = FetchOptions {
                model: model.clone(),
                cache_dir: handle.path().app_data_dir().map_err(|e| e.to_string())?.join(CACHE_FOLDER),
                proxy: PROXY.map(String::from),
            };
            let dir = fetch(&options, &events).map_err(|e| e.message)?;
            let _ = events.send(UiEvent::Loading);
            Model::load(&model, dir, THREADS).map_err(|e| e.message)?
        }
    };
    *cached = Some(loaded.clone());

    let context = CONTEXT.iter().map(|&term| term.to_owned()).collect();
    let options = ListenOptions { language, sample_rate, context };
    let session = Arc::new(loaded.listen(&options).map_err(|e| e.message)?);
    if let Some(old) = app.session.lock().unwrap().replace(session.clone()) {
        old.cancel().map_err(|e| e.message)?;
    }
    // The session is closed when both this thread and the app have dropped it.
    std::thread::spawn(move || {
        for event in session.events() {
            let event = match event {
                Event::Partial { words } => UiEvent::Partial { text: text(&words) },
                Event::Commit { words } => UiEvent::Commit { text: text(&words) },
                Event::Warning(w) => warning(w),
                Event::Done | Event::Cancelled => UiEvent::Done,
                Event::Error(error) => UiEvent::Error { message: error.message },
                _ => continue,
            };
            // Fails only when the window is gone.
            let _ = events.send(event);
        }
    });
    Ok(())
}

/// The body is raw little-endian f32 samples, so audio is not turned into JSON.
#[tauri::command]
fn push_audio(app: State<App>, request: Request) -> Result<(), String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected raw audio".into());
    };
    let pcm: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    match app.session.lock().unwrap().as_ref() {
        Some(session) => session.push_f32(&pcm).map_err(|e| e.message),
        None => Ok(()),
    }
}

#[tauri::command]
fn stop(app: State<App>) -> Result<(), String> {
    match app.session.lock().unwrap().take() {
        Some(session) => session.finish().map_err(|e| e.message),
        None => Ok(()),
    }
}

fn main() {
    tauri::Builder::default()
        .manage(App::default())
        .invoke_handler(tauri::generate_handler![models, start, push_audio, stop])
        .setup(|_app| {
            // WebKitGTK ships with the microphone switched off.
            #[cfg(target_os = "linux")]
            Manager::get_webview_window(_app, "main").expect("the config has it").with_webview(|webview| {
                use webkit2gtk::glib::prelude::Cast;
                use webkit2gtk::{
                    PermissionRequestExt, SettingsExt, UserMediaPermissionRequest, UserMediaPermissionRequestExt,
                    WebViewExt,
                };
                let view = webview.inner();
                if let Some(settings) = WebViewExt::settings(&view) {
                    settings.set_enable_media_stream(true);
                }
                view.connect_permission_request(|_, request| {
                    let microphone = request
                        .downcast_ref::<UserMediaPermissionRequest>()
                        .is_some_and(|media| media.is_for_audio_device() && !media.is_for_video_device());
                    if microphone {
                        request.allow();
                    }
                    // Everything else falls through to the default, which denies.
                    microphone
                });
            })?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building the app")
        .run(|handle, event| {
            if let RunEvent::Exit = event {
                handle.state::<App>().close();
            }
        });
}
