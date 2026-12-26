use adw::prelude::*;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gtk::{gio, glib};
use std::cell::Cell;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use barkeep_core::barcode;
use barkeep_core::card::BarcodeType;

// The camera is only reached through the camera portal, which hands over a
// PipeWire connection for `pipewiresrc`.
//
// THREADING NOTE: pipeline construction and set_state(Playing) both
// run on a background thread, not the GTK main thread, since the
// permission prompt and PipeWire negotiation both block, and doing that
// on the main thread would freeze the whole app's UI.
// AppSink::new_sample runs on GStreamer's own streaming thread once
// playing, and gstreamer-app requires that callback to be `Send`;
// GTK/libadwaita objects aren't thread-safe, so neither background
// context can touch them. Background work only writes into a plain
// `Arc<Mutex<...>>`, and a `glib` timeout source on the main thread
// polls that slot and is the only place that touches GTK or calls
// `on_detected`.

const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_CAMERA: &str = "org.freedesktop.portal.Camera";

fn portal_error(e: glib::Error) -> String {
    format!("The camera portal didn't respond: {e}")
}

/// Asks the camera portal for access. Blocks until the user answers the
/// permission prompt, so it must not run on the main thread.
fn request_portal_access(conn: &gio::DBusConnection) -> Result<(), String> {
    // The Response signal is delivered to the context that is the thread
    // default when subscribing, and nothing else iterates one on this
    // thread.
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| wait_for_portal_access(conn, &context))
        .map_err(|e| e.to_string())?
}

fn wait_for_portal_access(conn: &gio::DBusConnection, context: &glib::MainContext) -> Result<(), String> {
    let sender = conn
        .unique_name()
        .map(|name| name.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let token = format!("barkeep{}", glib::random_int());

    // Subscribed before the call so a fast response isn't missed.
    let response: Rc<Cell<Option<u32>>> = Rc::default();
    let subscription = {
        let response = response.clone();
        conn.signal_subscribe(
            Some(PORTAL_NAME),
            Some("org.freedesktop.portal.Request"),
            Some("Response"),
            Some(&format!("{PORTAL_PATH}/request/{sender}/{token}")),
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, _, _, parameters| {
                response.set(Some(parameters.child_value(0).get().unwrap_or(2)));
            },
        )
    };
    let options = glib::VariantDict::new(None);
    options.insert("handle_token", &token);
    let called = conn.call_sync(
        Some(PORTAL_NAME),
        PORTAL_PATH,
        PORTAL_CAMERA,
        "AccessCamera",
        Some(&glib::Variant::tuple_from_iter([options.end()])),
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    );
    while called.is_ok() && response.get().is_none() {
        context.iteration(true);
    }
    conn.signal_unsubscribe(subscription);
    called.map_err(portal_error)?;
    match response.get() {
        Some(0) => Ok(()),
        _ => Err("Barkeep doesn't have permission to use the camera.".to_string()),
    }
}

/// Opens a PipeWire connection limited to the cameras.
fn open_portal_remote(conn: &gio::DBusConnection) -> Result<OwnedFd, String> {
    let (reply, fds) = conn
        .call_with_unix_fd_list_sync(
            Some(PORTAL_NAME),
            PORTAL_PATH,
            PORTAL_CAMERA,
            "OpenPipeWireRemote",
            Some(&glib::Variant::tuple_from_iter([glib::VariantDict::new(None).end()])),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            gio::UnixFDList::NONE,
            gio::Cancellable::NONE,
        )
        .map_err(portal_error)?;
    let fd = reply
        .child_value(0)
        .get::<glib::variant::Handle>()
        .zip(fds)
        .and_then(|(index, fds)| fds.get(index.0).ok())
        .ok_or("The camera portal didn't return a connection.")?;
    // SAFETY: UnixFDList::get returns a duplicate that the caller owns.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// None for "undefined", which iio-sensor-proxy reports until the first
/// measurement after a claim.
fn orientation_to_videoflip_method(orientation: &str) -> Option<&'static str> {
    match orientation {
        "normal" => Some("none"),
        "left-up" => Some("clockwise"),
        "right-up" => Some("counterclockwise"),
        "bottom-up" => Some("rotate-180"),
        _ => None,
    }
}

const SENSOR_PROXY_NAME: &str = "net.hadess.SensorProxy";
const SENSOR_PROXY_PATH: &str = "/net/hadess/SensorProxy";

fn sensor_proxy_call(
    conn: &gio::DBusConnection,
    interface: &str,
    method: &str,
    parameters: Option<&glib::Variant>,
) -> Option<glib::Variant> {
    conn.call_sync(
        Some(SENSOR_PROXY_NAME),
        SENSOR_PROXY_PATH,
        interface,
        method,
        parameters,
        None,
        gio::DBusCallFlags::NONE,
        -1,
        gio::Cancellable::NONE,
    )
    .ok()
}

/// Reads the property directly each time. gio::DBusProxy only caches
/// properties and refreshes them from the main loop, which the polling
/// thread in spawn_orientation_tracker doesn't have.
fn read_sensor_property(conn: &gio::DBusConnection, property: &str) -> Option<glib::Variant> {
    let reply = sensor_proxy_call(
        conn,
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&(SENSOR_PROXY_NAME, property).to_variant()),
    )?;
    let (value,) = reply.get::<(glib::Variant,)>()?;
    Some(value)
}

fn read_rotation(conn: &gio::DBusConnection) -> Option<&'static str> {
    orientation_to_videoflip_method(read_sensor_property(conn, "AccelerometerOrientation")?.str()?)
}

/// Waits up to a second for iio-sensor-proxy's first measurement, used
/// only to pick a starting videoflip method before the pipeline
/// starts. Live tracking (spawn_orientation_tracker) is what keeps the
/// preview correct as the phone rotates: an earlier version only
/// queried orientation once at dialog-open and never noticed rotation
/// afterward. "none" on any failure.
fn detect_preview_rotation() -> &'static str {
    (|| -> Option<&'static str> {
        let conn = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()?;
        if !read_sensor_property(&conn, "HasAccelerometer")?.get::<bool>()? {
            return None;
        }
        sensor_proxy_call(&conn, SENSOR_PROXY_NAME, "ClaimAccelerometer", None)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        let mut rotation = read_rotation(&conn);
        while rotation.is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
            rotation = read_rotation(&conn);
        }
        sensor_proxy_call(&conn, SENSOR_PROXY_NAME, "ReleaseAccelerometer", None);
        rotation
    })()
    .unwrap_or("none")
}

/// Claims the accelerometer for the lifetime of the scan dialog and
/// polls AccelerometerOrientation on a background thread, updating
/// `videoflip`'s `method` property live via a main-thread timer.
/// `should_stop` lets the background thread notice the dialog closed
/// and release the accelerometer.
fn spawn_orientation_tracker(videoflip: gst::Element, dialog_weak: glib::WeakRef<adw::Dialog>) {
    let latest: Arc<Mutex<Option<&'static str>>> = Arc::default();
    let should_stop = Arc::new(AtomicBool::new(false));

    {
        let latest = latest.clone();
        let should_stop = should_stop.clone();
        std::thread::spawn(move || {
            let Some(conn) = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok() else {
                return;
            };
            if sensor_proxy_call(&conn, SENSOR_PROXY_NAME, "ClaimAccelerometer", None).is_none() {
                return;
            }

            while !should_stop.load(Ordering::SeqCst) {
                if let Some(rotation) = read_rotation(&conn) {
                    *latest.lock().unwrap() = Some(rotation);
                }
                std::thread::sleep(std::time::Duration::from_millis(400));
            }

            sensor_proxy_call(&conn, SENSOR_PROXY_NAME, "ReleaseAccelerometer", None);
        });
    }

    let applied: Cell<Option<&'static str>> = Cell::default();
    glib::source::timeout_add_local(std::time::Duration::from_millis(150), move || {
        if dialog_weak.upgrade().is_none() {
            should_stop.store(true, Ordering::SeqCst);
            return glib::ControlFlow::Break;
        }
        let latest = *latest.lock().unwrap();
        if let Some(current) = latest.filter(|_| latest != applied.get()) {
            applied.set(latest);
            // Sets videoflip's "method" from its string nick, matching
            // how build_pipeline_string sets it initially.
            videoflip.set_property_from_str("method", current);
        }
        glib::ControlFlow::Continue
    });
}

/// Builds the full pipeline description for a given source stage.
///
/// videoflip is only on the preview leg, not the scan leg: the
/// barcode decoder already handles every rotation (see
/// barcode::FrameScanner). Named (`name=rotate`) so
/// spawn_orientation_tracker can look it up and update `method` live
/// after the pipeline is playing; the value baked in via
/// detect_preview_rotation() is only a starting point.
///
/// `zoom` is set up by zoom_to_centre().
///
/// The leaky queues drop frames while the decoder is busy. Without them,
/// slow decoding holds back the camera and the preview with it.
fn build_pipeline_string(source_stage: &str) -> String {
    let rotation = detect_preview_rotation();

    format!(
        "{source_stage} ! videoconvert ! videocrop name=zoom ! tee name=t \
         t. ! queue leaky=downstream max-size-buffers=2 ! \
         videoscale ! video/x-raw,width=[1,640],pixel-aspect-ratio=1/1 ! \
         videoflip name=rotate method={rotation} ! gtk4paintablesink name=preview_sink \
         t. ! queue leaky=downstream max-size-buffers=1 ! \
         videoconvert ! videoscale ! \
         video/x-raw,format=GRAY8,width=[1,640],height=[1,640],pixel-aspect-ratio=1/1 ! \
         appsink name=scan_sink emit-signals=true max-buffers=1 drop=true sync=false"
    )
}


enum PipelineOutcome {
    Ready(gst::Pipeline),
    Error(String),
}

/// Crops to the middle half of the picture, which the preview then shows
/// at twice the size. Phone cameras can't focus up close, and the zoom
/// makes a code fill the preview from a distance where they can.
fn zoom_to_centre(crop: &gst::Element) {
    let Some(pad) = crop.static_pad("sink") else {
        return;
    };
    let crop = crop.downgrade();
    // The size is only known once the camera's format arrives.
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
        if let (Some(crop), Some(gst::EventView::Caps(caps))) =
            (crop.upgrade(), info.event().map(|event| event.view()))
        {
            if let Ok(video) = gstreamer_video::VideoInfo::from_caps(caps.caps()) {
                // Odd offsets would misalign the color planes.
                let (x, y) = ((video.width() / 4) as i32 & !1, (video.height() / 4) as i32 & !1);
                crop.set_properties(&[("left", &x), ("right", &x), ("top", &y), ("bottom", &y)]);
            }
        }
        gst::PadProbeReturn::Ok
    });
}

fn launch_pipeline(source_stage: &str) -> Result<gst::Pipeline, String> {
    let pipeline = gst::parse::launch(&build_pipeline_string(source_stage))
        .map_err(|e| format!("Couldn't build the camera pipeline: {e}"))?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "Internal error: parsed pipeline wasn't a Pipeline".to_string())?;
    if let Some(crop) = pipeline.by_name("zoom") {
        zoom_to_centre(&crop);
    }
    Ok(pipeline)
}

fn start_camera() -> Result<gst::Pipeline, String> {
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).map_err(portal_error)?;
    request_portal_access(&conn)?;
    // pipewiresrc duplicates the descriptor, so this copy can close once the
    // pipeline is playing.
    let fd = open_portal_remote(&conn)?;
    // Formats in order of preference. A modest size keeps conversion cheap.
    // Without a pixel aspect ratio, pipewiresrc can report a nonsense one
    // that squashes the picture.
    let pipeline = launch_pipeline(&format!(
        "pipewiresrc fd={} always-copy=true ! capsfilter caps=\"\
         video/x-raw,width=[320,1280],height=[240,1280],pixel-aspect-ratio=1/1;\
         video/x-raw,pixel-aspect-ratio=1/1;\
         video/x-raw\"",
        fd.as_raw_fd()
    ))?;
    // A camera that can't be opened is only reported once the pipeline tries
    // to run, after set_state returns.
    if pipeline.set_state(gst::State::Playing).is_ok()
        && pipeline.state(gst::ClockTime::from_seconds(10)).0.is_ok()
    {
        return Ok(pipeline);
    }
    let _ = pipeline.set_state(gst::State::Null);
    Err("The camera couldn't be started.".to_string())
}

/// Replaces the dialog's content with what went wrong and a way to scan
/// from an image instead.
fn show_scan_failure(dialog: &adw::Dialog, window: &glib::WeakRef<adw::ApplicationWindow>, message: &str) {
    let image_button = gtk::Button::builder()
        .label("Scan from Image")
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    {
        let dialog = dialog.downgrade();
        let window = window.clone();
        image_button.connect_clicked(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
            if let Some(window) = window.upgrade() {
                let _ = WidgetExt::activate_action(&window, "win.scan-image", None);
            }
        });
    }
    let status = adw::StatusPage::builder()
        .icon_name("camera-disabled-symbolic")
        .title("Camera Not Available")
        .description(glib::markup_escape_text(message))
        .child(&image_button)
        .build();

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("Scan Code", "")));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&status));
    dialog.set_child(Some(&toolbar));
}

/// Opens a modal scanning dialog with a live camera preview. Calls
/// `on_detected(value, format)` the moment a barcode/QR is found in a
/// frame, then closes itself. If the camera can't be used, the dialog
/// says why and offers scanning from an image.
pub fn open_scan_dialog(
    window: &adw::ApplicationWindow,
    on_detected: impl Fn(String, BarcodeType) + 'static,
) {
    let status_label = gtk::Label::new(Some("Starting camera\u{2026}"));
    status_label.add_css_class("dim-label");
    let spinner = gtk::Spinner::builder().spinning(true).build();

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 12);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(16);
    vbox.set_margin_end(16);
    vbox.set_valign(gtk::Align::Center);
    vbox.append(&spinner);
    vbox.append(&status_label);

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("Scan Code", "")));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&vbox));

    let dialog = adw::Dialog::builder()
        .title("Scan Code")
        .content_width(420)
        .content_height(480)
        .child(&toolbar)
        .build();
    dialog.present(Some(window));

    // Pipeline construction and set_state(Playing) both happen off the
    // GTK main thread. The dialog above already shows a loading state
    // by the time this spawns, so a slow camera backend only delays
    // the preview, not the whole app.
    let outcome: Arc<Mutex<Option<PipelineOutcome>>> = Arc::new(Mutex::new(None));
    {
        let outcome = outcome.clone();
        std::thread::spawn(move || {
            if let Err(e) = gst::init() {
                *outcome.lock().unwrap() = Some(PipelineOutcome::Error(format!(
                    "GStreamer failed to initialize: {e}"
                )));
                return;
            }

            *outcome.lock().unwrap() = Some(match start_camera() {
                Ok(pipeline) => PipelineOutcome::Ready(pipeline),
                Err(message) => PipelineOutcome::Error(message),
            });
        });
    }

    // Polls every 50ms for the background thread's result.
    //
    // on_detected is wrapped in Option since timeout_add_local requires a
    // repeatable FnMut, but this closure only needs to use it once.
    // Option::take() is a mutation
    // through &mut self, which FnMut permits, rather than a move out
    // of the environment.
    let dialog_weak = dialog.downgrade();
    let mut on_detected = Some(on_detected);
    let window_weak = window.downgrade();
    glib::source::timeout_add_local(std::time::Duration::from_millis(50), move || {
        let Some(found) = outcome.lock().unwrap().take() else {
            return glib::ControlFlow::Continue;
        };

        match found {
            PipelineOutcome::Error(message) => {
                if let Some(dialog) = dialog_weak.upgrade() {
                    show_scan_failure(&dialog, &window_weak, &message);
                }
            }
            PipelineOutcome::Ready(pipeline) => {
                let Some(dialog) = dialog_weak.upgrade() else {
                    // Spawned onto its own thread rather than called
                    // directly; see dialog.connect_closed below for
                    // why (same fix, lower risk here since the
                    // pipeline has already reached Playing).
                    std::thread::spawn(move || {
                        let _ = pipeline.set_state(gst::State::Null);
                    });
                    return glib::ControlFlow::Break;
                };
                if let Some(on_detected) = on_detected.take() {
                    finish_scan_dialog(&dialog, &window_weak, pipeline, on_detected);
                }
            }
        }

        glib::ControlFlow::Break
    });
}

/// Replaces the dialog's "Starting camera..." placeholder with the
/// real live preview and barcode scanner, once open_scan_dialog's
/// background thread confirms the pipeline is already playing (this
/// function doesn't call set_state itself).
fn finish_scan_dialog(
    dialog: &adw::Dialog,
    window: &glib::WeakRef<adw::ApplicationWindow>,
    pipeline: gst::Pipeline,
    on_detected: impl Fn(String, BarcodeType) + 'static,
) {
    let preview_sink_element = match pipeline.by_name("preview_sink") {
        Some(e) => e,
        None => {
            show_scan_failure(dialog, window, "Internal error: pipeline has no 'preview_sink' element");
            return;
        }
    };
    let paintable = preview_sink_element.property::<gtk::gdk::Paintable>("paintable");

    // Keeps the preview upright as the phone rotates while the dialog
    // is open (see spawn_orientation_tracker). Missing "rotate" means
    // build_pipeline_string changed without this call site being
    // updated; not fatal, just skips live tracking.
    if let Some(videoflip) = pipeline.by_name("rotate") {
        spawn_orientation_tracker(videoflip, dialog.downgrade());
    }

    let picture = gtk::Picture::builder()
        .paintable(&paintable)
        .content_fit(gtk::ContentFit::Contain)
        .height_request(320)
        .build();

    let status_label = gtk::Label::new(Some("Point the camera at a barcode or QR code"));
    status_label.add_css_class("dim-label");

    let vbox = gtk::Box::new(gtk::Orientation::Vertical, 12);
    vbox.set_margin_top(16);
    vbox.set_margin_bottom(16);
    vbox.set_margin_start(16);
    vbox.set_margin_end(16);
    vbox.append(&picture);
    vbox.append(&status_label);

    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new("Scan Code", "")));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&vbox));
    dialog.set_child(Some(&toolbar));

    // Stop the pipeline whenever the dialog goes away. Pipeline is
    // thread-safe to hold/clone across threads (unlike GTK objects),
    // but a synchronous set_state(Null) here, on the main thread,
    // would block the whole app if it races the background-thread
    // set_state(Playing) from open_scan_dialog: GStreamer's
    // state-change machinery has to serialize the two, and the main
    // thread can't return to let the process exit while blocked. This
    // fixes a real symptom: the app freezing and outliving the window
    // after the dialog was closed while the camera was still starting.
    // Spawned onto its own thread so the main thread is never blocked.
    {
        let pipeline = pipeline.clone();
        dialog.connect_closed(move |_| {
            let pipeline = pipeline.clone();
            std::thread::spawn(move || {
                let _ = pipeline.set_state(gst::State::Null);
            });
        });
    }

    let appsink = match pipeline
        .by_name("scan_sink")
        .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
    {
        Some(a) => a,
        None => {
            show_scan_failure(dialog, window, "Internal error: pipeline has no 'scan_sink' AppSink");
            return;
        }
    };

    // Thread-safe hand-off slot: written from the GStreamer streaming
    // thread inside `new_sample`, read from the main thread's poll.
    let result_slot: Arc<Mutex<Option<(String, BarcodeType)>>> = Arc::new(Mutex::new(None));
    let already_found = Arc::new(AtomicBool::new(false));

    {
        let result_slot = result_slot.clone();
        let already_found = already_found.clone();
        let scanner = Mutex::new(barcode::FrameScanner::default());
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |appsink| {
                    // result_slot, already_found are Send/Sync;
                    // deliberately nothing GTK-related is touched in
                    // this closure.
                    if already_found.load(Ordering::SeqCst) {
                        return Ok(gst::FlowSuccess::Ok);
                    }
                    let sample = appsink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let caps = sample.caps().ok_or(gst::FlowError::Error)?;
                    let info = gstreamer_video::VideoInfo::from_caps(caps)
                        .map_err(|_| gst::FlowError::Error)?;
                    let map = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                    // Rows are padded when the width isn't a multiple of four.
                    let width = info.width() as usize;
                    let pixels: Vec<u8> = map
                        .chunks(info.stride()[0] as usize)
                        .take(info.height() as usize)
                        .flat_map(|row| &row[..width.min(row.len())])
                        .copied()
                        .collect();

                    if let Some((value, format)) =
                        scanner.lock().unwrap().scan(&pixels, info.width(), info.height())
                    {
                        already_found.store(true, Ordering::SeqCst);
                        // Deliberately NOT calling pipeline.set_state()
                        // here. This callback runs on one of the
                        // pipeline's own streaming threads; calling
                        // set_state(Null) synchronously from inside it
                        // makes the state-change machinery try to join
                        // that same thread from within itself, which
                        // deadlocks. This was the actual cause of a
                        // reported total app lockup and runaway memory:
                        // once deadlocked, the pipeline can never stop,
                        // so buffers keep queuing with nothing draining
                        // them. Only writing to result_slot here and
                        // letting the main-thread poll below do the
                        // state change, from a different thread than
                        // the one whose state is changing, avoids that.
                        *result_slot.lock().unwrap() = Some((value, format));
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
    }

    // Main-thread poll: this closure is NOT required to be Send (it's
    // `timeout_add_local`, tied to the calling thread's MainContext, the
    // GTK main thread here), so it's free to capture `on_detected` and
    // the dialog directly.
    {
        let result_slot = result_slot.clone();
        let dialog_weak = dialog.downgrade();
        let pipeline = pipeline.clone();
        glib::source::timeout_add_local(std::time::Duration::from_millis(50), move || {
            if dialog_weak.upgrade().is_none() {
                return glib::ControlFlow::Break;
            }
            let found = result_slot.lock().unwrap().take();
            match found {
                Some((value, format)) => {
                    // Stopping the pipeline here, not in the appsink
                    // callback above, is the fix; see the comment
                    // there. Spawned rather than called directly, same
                    // reasoning as dialog.connect_closed above.
                    {
                        let pipeline = pipeline.clone();
                        std::thread::spawn(move || {
                            let _ = pipeline.set_state(gst::State::Null);
                        });
                    }
                    on_detected(value, format);
                    if let Some(dialog) = dialog_weak.upgrade() {
                        dialog.close();
                    }
                    glib::ControlFlow::Break
                }
                None => glib::ControlFlow::Continue,
            }
        });
    }
}
