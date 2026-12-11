//! Android shell for FigCraft.
#![cfg(target_os = "android")]

use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use figcraft_engine::Session;
use figcraft_ui_egui::{ContentsFuture, FigApp, ManyContentsFuture, Services};
use jni::objects::{JByteArray, JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use winit::platform::android::activity::AndroidApp;

type File = Result<(String, Vec<u8>), String>;

/// The file picker in progress.
struct Pick {
    files: Vec<File>,
    done: bool,
    waker: Option<Waker>,
}

static PICK: Mutex<Pick> = Mutex::new(Pick { files: Vec::new(), done: false, waker: None });

fn pick() -> MutexGuard<'static, Pick> {
    PICK.lock().unwrap_or_else(PoisonError::into_inner)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ai_storyteller_figcraft_MainActivity_nativeFile<'a>(mut env: JNIEnv<'a>, _class: JClass<'a>, name: JString<'a>, bytes: JByteArray<'a>) {
    let Ok(name) = env.get_string(&name).map(String::from) else { return };
    let Ok(bytes) = env.convert_byte_array(&bytes) else { return };
    pick().files.push(Ok((name, bytes)));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ai_storyteller_figcraft_MainActivity_nativeDone<'a>(_env: JNIEnv<'a>, _class: JClass<'a>) {
    let waker = {
        let mut p = pick();
        p.done = true;
        p.waker.take()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
}

struct Picking;

impl Future for Picking {
    type Output = Option<Vec<File>>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut p = pick();
        if !p.done {
            p.waker = Some(cx.waker().clone());
            return Poll::Pending;
        }
        let files = std::mem::take(&mut p.files);
        Poll::Ready((!files.is_empty()).then_some(files))
    }
}

/// Runs `f` with a JNI environment and the activity object.
fn with_activity<T>(app: &AndroidApp, f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Result<T, String> {
    // SAFETY: android-activity keeps both pointers valid while the app runs.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|e| e.to_string())?;
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    let mut env = vm.attach_current_thread().map_err(|e| e.to_string())?;
    f(&mut env, &activity).map_err(|e| e.to_string())
}

struct AndroidServices(AndroidApp);

impl AndroidServices {
    fn open(&self, multiple: bool) {
        *pick() = Pick { files: Vec::new(), done: false, waker: None };
        let shown = with_activity(&self.0, |env, activity| env.call_method(activity, "openFiles", "(Z)V", &[JValue::from(multiple)]).map(drop));
        if let Err(e) = shown {
            log::error!("couldn't open the file picker: {e}");
            pick().done = true;
        }
    }
}

impl Services for AndroidServices {
    fn pick_open_contents(&mut self, _title: &str, _exts: &[&str]) -> Option<ContentsFuture> {
        self.open(false);
        Some(Box::pin(async { Picking.await.and_then(|files| files.into_iter().next()) }))
    }
    fn pick_open_contents_many(&mut self, _title: &str, _exts: &[&str]) -> Option<ManyContentsFuture> {
        self.open(true);
        Some(Box::pin(Picking))
    }
    fn downloads(&self) -> bool {
        true
    }
    /// Saves into Downloads/FigCraft.
    fn download(&mut self, name: &str, bytes: &[u8]) -> bool {
        with_activity(&self.0, |env, activity| {
            let name = env.new_string(name)?;
            let data = env.byte_array_from_slice(bytes)?;
            env.call_method(activity, "saveFile", "(Ljava/lang/String;[B)Z", &[JValue::Object(&name), JValue::Object(&data)])?.z()
        })
        .unwrap_or(false)
    }
}

struct Shell(FigApp);

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        figcraft_ui_egui::windows::guard(&mut self.0, ctx, |fig| fig.background_tick(ctx));
        self.0.close_path(ctx);
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, _input: &mut egui::RawInput) {
        self.0.before_input(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
    }
}

#[unsafe(no_mangle)]
fn android_main(android: AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("FigCraft"));
    let options = eframe::NativeOptions { android_app: Some(android.clone()), ..Default::default() };
    let result = eframe::run_native(
        "FigCraft",
        options,
        Box::new(move |cc| {
            figcraft_ui_egui::framework::install(&cc.egui_ctx)?;
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                figcraft_text::scan_system_fonts();
                ctx.request_repaint();
            });
            Ok(Box::new(Shell(FigApp::new(Session::empty(), Box::new(AndroidServices(android))))))
        }),
    );
    if let Err(e) = result {
        log::error!("FigCraft stopped: {e}");
    }
}
