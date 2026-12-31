#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::State;
use tauri::ipc::{Channel, InvokeBody, Request};
use vocal_mage::catalogue::{self, Job};
use vocal_mage::{Event, ListenOptions, Model, Session, Word};
use vocal_mage_fetch::FetchOptions;

#[derive(Default)]
struct App {
    /// The last model loaded, kept so that starting again is instant.
    model: Mutex<Option<Model>>,
    /// The session being fed by the microphone.
    session: Mutex<Option<Arc<Session>>>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum UiEvent {
    Progress { done: u64, total: u64 },
    Partial { text: String },
    Commit { text: String },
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

/// Download what is missing, then load.
fn load(id: &str, events: &Channel<UiEvent>) -> vocal_mage::Result<Model> {
    let options = FetchOptions { model: id.into(), cache_dir: None };
    for event in vocal_mage_fetch::fetch(&options)?.events() {
        match event {
            Event::Progress { done, total } => drop(events.send(UiEvent::Progress { done, total })),
            Event::Error(error) => return Err(error),
            _ => {}
        }
    }
    Model::load(id, vocal_mage_fetch::model_dir(&options)?)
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
    app: State<App>,
    model: String,
    language: String,
    sample_rate: u32,
    events: Channel<UiEvent>,
) -> Result<(), String> {
    let mut cached = app.model.lock().unwrap();
    let loaded = match cached.as_ref().filter(|m| m.info().id == model) {
        Some(loaded) => loaded.clone(),
        None => load(&model, &events).map_err(|e| e.message)?,
    };
    *cached = Some(loaded.clone());

    let options = ListenOptions { language, sample_rate, context: Vec::new() };
    let session = Arc::new(loaded.listen(&options).map_err(|e| e.message)?);
    if let Some(old) = app.session.lock().unwrap().replace(session.clone()) {
        // Already finished sessions reject this, which is fine.
        let _ = old.cancel();
    }
    std::thread::spawn(move || {
        for event in session.events() {
            let event = match event {
                Event::Partial { words } => UiEvent::Partial { text: text(&words) },
                Event::Commit { words } => UiEvent::Commit { text: text(&words) },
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
            tauri::Manager::get_webview_window(_app, "main").expect("the config has it").with_webview(|webview| {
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
        .run(tauri::generate_context!())
        .expect("error while running the app");
}
