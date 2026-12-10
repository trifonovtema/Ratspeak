//! Device location for the map and location sharing.
//!
//! WKWebView on macOS never grants `navigator.geolocation` to a wry window
//! (its UI delegate answers only camera and microphone requests), and on iOS
//! the WebView prompt names the page instead of the app. Apple builds
//! therefore ask Core Location directly, on the main thread, answered through
//! a channel. Other platforms report `unsupported` and the page uses
//! `navigator.geolocation` instead.
//!
//! One location manager keeps updating from the first request until the page
//! stops sharing ([`device_location_stop`]). A one-shot `requestLocation`
//! per call does not work on a Mac: Core Location answers it with "location
//! unknown" a few milliseconds after the request whenever it has no position
//! cached, while the Wi-Fi scan that would find one runs only about once a
//! minute. A running manager waits through that, and a recent position
//! answers at once.
//!
//! While the person shares, the page also turns on [`device_location_follow`]:
//! the platform's own fixes are kept here and sent to contacts from Rust every
//! half minute, so sharing goes on while the page sleeps (a phone app in the
//! background, a hidden window). iOS keeps Core Location running in the
//! background for it; Android moves updates into its foreground service.

// Only Apple builds read Core Location; elsewhere the command answers
// `unsupported` and the rest of this module is unused.
#![cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::Manager;

/// A position as `publish_my_location` takes it. Optional fields are left out
/// when the platform marks them invalid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct DeviceFix {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub altitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bearing: Option<f64>,
    pub accuracy: f64,
}

/// Errors the page tells apart. The string is the whole error: the page
/// matches on it, so it carries no other text.
pub const DENIED: &str = "denied";
pub const UNAVAILABLE: &str = "unavailable";
pub const TIMEOUT: &str = "timeout";
#[cfg_attr(
    all(any(target_os = "macos", target_os = "ios"), not(test)),
    allow(dead_code)
)]
pub const UNSUPPORTED: &str = "unsupported";

/// Whether the app sends its own fixes, and whether its loop runs.
static FOLLOW: AtomicBool = AtomicBool::new(false);
static FOLLOW_LOOP: AtomicBool = AtomicBool::new(false);
/// The platform's newest fix, for the follow loop.
static LATEST: Mutex<Option<(DeviceFix, Instant)>> = Mutex::new(None);
/// How often the loop hands the newest fix on; each share's own interval
/// decides what is sent.
const FOLLOW_EVERY: Duration = Duration::from_secs(30);
/// An older fix is not sent: the device may have stopped answering.
const FOLLOW_MAX_AGE: Duration = Duration::from_secs(5 * 60);

pub(crate) fn remember_fix(fix: DeviceFix) {
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some((fix, Instant::now()));
}

/// A fix from Android's location service; missing fields arrive as NaN.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn remember_android_fix(
    latitude: f64,
    longitude: f64,
    accuracy: f64,
    altitude: f64,
    speed: f64,
    bearing: f64,
) {
    let or_invalid = |value: f64| if value.is_finite() { value } else { -1.0 };
    let altitude_ok = if altitude.is_finite() { 1.0 } else { -1.0 };
    if let Some(fix) = fix_from_parts(
        latitude,
        longitude,
        accuracy,
        altitude,
        altitude_ok,
        or_invalid(speed),
        or_invalid(bearing),
    ) {
        remember_fix(fix);
    }
}

fn fresh_fix() -> Option<DeviceFix> {
    LATEST
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .filter(|(_, at)| at.elapsed() < FOLLOW_MAX_AGE)
        .map(|(fix, _)| fix)
}

/// Start or stop sending fixes from here; the page turns it on while any
/// share is on and off when the last one ends.
#[tauri::command]
pub fn device_location_follow(app: tauri::AppHandle, active: bool) {
    FOLLOW.store(active, Ordering::SeqCst);
    platform_follow(&app, active);
    if active && !FOLLOW_LOOP.swap(true, Ordering::SeqCst) {
        tauri::async_runtime::spawn(follow_loop(app));
    }
}

fn platform_follow(app: &tauri::AppHandle, active: bool) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let _ = app.run_on_main_thread(move || apple::follow(active));
    }
    #[cfg(target_os = "android")]
    {
        let _ = app;
        crate::mobile_native::set_location_follow(active);
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "android")))]
    {
        let _ = (app, active);
    }
}

async fn follow_loop(app: tauri::AppHandle) {
    loop {
        tokio::time::sleep(FOLLOW_EVERY).await;
        if !FOLLOW.load(Ordering::SeqCst) {
            FOLLOW_LOOP.store(false, Ordering::SeqCst);
            // Turned on again meanwhile: keep this loop instead of a second.
            if FOLLOW.load(Ordering::SeqCst) && !FOLLOW_LOOP.swap(true, Ordering::SeqCst) {
                continue;
            }
            return;
        }
        let (Some(fix), Some(state)) = (
            fresh_fix(),
            app.try_state::<Arc<ratspeak_tauri::state::AppState>>(),
        ) else {
            continue;
        };
        let args = ratspeak_tauri::commands::location::PublishMyLocationArgs {
            latitude: fix.latitude,
            longitude: fix.longitude,
            altitude: fix.altitude,
            speed: fix.speed,
            bearing: fix.bearing,
            accuracy: Some(fix.accuracy),
        };
        let result = ratspeak_tauri::commands::location::publish_fix(&state, args).await;
        // Every share ended (or expired) while the page slept, the Map page
        // was turned off, or there is no identity to share for (a factory
        // reset): stop the device.
        let done = match &result {
            Ok(value) => value["sharing"] == 0,
            Err(error) => error.code == "conflict",
        };
        if done {
            FOLLOW.store(false, Ordering::SeqCst);
            platform_follow(&app, false);
            device_location_stop(app.clone());
        }
    }
}

#[tauri::command]
pub async fn device_location(app: tauri::AppHandle) -> Result<DeviceFix, String> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        use std::time::Duration;

        // With Location Services off no prompt ever appears, so a request
        // would only wait out its timeout. Apple asks that this check stay off
        // the main thread.
        let enabled = tauri::async_runtime::spawn_blocking(apple::services_enabled)
            .await
            .unwrap_or(false);
        if !enabled {
            return Err(UNAVAILABLE.to_string());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || apple::request(tx))
            .map_err(|_| UNAVAILABLE.to_string())?;
        // The wait for a position starts once the person has answered the
        // permission question: it can stay on screen for a long time.
        tauri::async_runtime::spawn_blocking(move || {
            const STEP: Duration = Duration::from_secs(1);
            let mut waited = Duration::ZERO;
            let mut asked = Duration::ZERO;
            loop {
                match rx.recv_timeout(STEP) {
                    Ok(result) => return result,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(UNAVAILABLE.to_string())
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if apple::asking() && asked < Duration::from_secs(10 * 60) {
                            asked += STEP;
                        } else {
                            waited += STEP;
                        }
                        if waited >= Duration::from_secs(45) {
                            return Err(TIMEOUT.to_string());
                        }
                    }
                }
            }
        })
        .await
        .map_err(|_| UNAVAILABLE.to_string())?
    }

    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        let _ = app;
        Err(UNSUPPORTED.to_string())
    }
}

/// Stop following the device's location; the page calls this when it stops
/// sharing. A later [`device_location`] starts again.
#[tauri::command]
pub fn device_location_stop(app: tauri::AppHandle) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let _ = app.run_on_main_thread(apple::stop);
    }

    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        let _ = app;
    }
}

/// Fields Core Location marks invalid with a negative value become `None`;
/// a fix without a usable position is no fix.
fn fix_from_parts(
    latitude: f64,
    longitude: f64,
    horizontal_accuracy: f64,
    altitude: f64,
    vertical_accuracy: f64,
    speed: f64,
    course: f64,
) -> Option<DeviceFix> {
    let finite = [latitude, longitude, horizontal_accuracy];
    if finite.iter().any(|value| !value.is_finite())
        || horizontal_accuracy < 0.0
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return None;
    }
    let valid = |value: f64, ok: bool| (ok && value.is_finite()).then_some(value);
    Some(DeviceFix {
        latitude,
        longitude,
        altitude: valid(altitude, vertical_accuracy > 0.0),
        speed: valid(speed, speed >= 0.0),
        bearing: valid(course, course >= 0.0),
        accuracy: horizontal_accuracy,
    })
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple {
    use std::cell::{Cell, RefCell};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::Sender;
    use std::time::{Duration, Instant};

    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_core_location::{
        kCLLocationAccuracyBest, CLAuthorizationStatus, CLLocation, CLLocationManager,
        CLLocationManagerDelegate,
    };
    use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};

    use super::{fix_from_parts, DeviceFix, DENIED, UNAVAILABLE};

    type Reply = Sender<Result<DeviceFix, String>>;

    /// `kCLErrorLocationUnknown`: no position yet. Core Location keeps
    /// trying, so this is no answer.
    const CL_ERROR_LOCATION_UNKNOWN: isize = 0;
    /// `kCLErrorDenied`: the user or a policy turned location off for the app.
    const CL_ERROR_DENIED: isize = 1;
    /// A position this recent answers a request at once.
    const FRESH: Duration = Duration::from_secs(60);

    pub(super) struct Ivars {
        waiting: RefCell<Vec<Reply>>,
        last: Cell<Option<(DeviceFix, Instant)>>,
        updating: Cell<bool>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "RatspeakDeviceLocationDelegate"]
        #[ivars = Ivars]
        pub(super) struct LocationDelegate;

        unsafe impl NSObjectProtocol for LocationDelegate {}

        unsafe impl CLLocationManagerDelegate for LocationDelegate {
            #[unsafe(method(locationManager:didUpdateLocations:))]
            fn did_update_locations(
                &self,
                _manager: &CLLocationManager,
                locations: &NSArray<CLLocation>,
            ) {
                let Some(location) = locations.lastObject() else {
                    return;
                };
                let fix = unsafe {
                    let coordinate = location.coordinate();
                    fix_from_parts(
                        coordinate.latitude,
                        coordinate.longitude,
                        location.horizontalAccuracy(),
                        location.altitude(),
                        location.verticalAccuracy(),
                        location.speed(),
                        location.course(),
                    )
                };
                // An unusable position is skipped; the next one may do.
                if let Some(fix) = fix {
                    super::remember_fix(fix);
                    self.ivars().last.set(Some((fix, Instant::now())));
                    self.answer(Ok(fix));
                }
            }

            #[unsafe(method(locationManager:didFailWithError:))]
            fn did_fail(&self, manager: &CLLocationManager, error: &NSError) {
                match error.code() {
                    CL_ERROR_LOCATION_UNKNOWN => {}
                    CL_ERROR_DENIED => {
                        self.ivars().last.set(None);
                        self.halt(manager);
                        self.answer(Err(DENIED.to_string()));
                    }
                    _ => self.answer(Err(UNAVAILABLE.to_string())),
                }
            }

            #[unsafe(method(locationManagerDidChangeAuthorization:))]
            fn did_change_authorization(&self, manager: &CLLocationManager) {
                if unsafe { manager.authorizationStatus() } != CLAuthorizationStatus::NotDetermined
                {
                    ASKING.store(false, Ordering::SeqCst);
                }
                // A revoked permission ends updates and forgets the last
                // position even when no request is waiting, so a later
                // request never gets it back.
                if refused(unsafe { manager.authorizationStatus() }) {
                    self.ivars().last.set(None);
                    self.halt(manager);
                }
                self.advance(manager);
            }
        }
    );

    impl LocationDelegate {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Ivars {
                waiting: RefCell::new(Vec::new()),
                last: Cell::new(None),
                updating: Cell::new(false),
            });
            unsafe { msg_send![super(this), init] }
        }

        /// Start updates once permission allows them; fail the waiting
        /// requests once it never will.
        fn advance(&self, manager: &CLLocationManager) {
            if self.ivars().waiting.borrow().is_empty() {
                return;
            }
            let status = unsafe { manager.authorizationStatus() };
            if status == CLAuthorizationStatus::NotDetermined {
                ASKING.store(true, Ordering::SeqCst);
                unsafe { manager.requestWhenInUseAuthorization() };
            } else if refused(status) {
                self.halt(manager);
                self.answer(Err(DENIED.to_string()));
            } else if !self.ivars().updating.replace(true) {
                unsafe { manager.startUpdatingLocation() };
            }
        }

        fn halt(&self, manager: &CLLocationManager) {
            if self.ivars().updating.replace(false) {
                unsafe { manager.stopUpdatingLocation() };
            }
        }

        fn answer(&self, result: Result<DeviceFix, String>) {
            let waiting = std::mem::take(&mut *self.ivars().waiting.borrow_mut());
            for reply in waiting {
                let _ = reply.send(result.clone());
            }
        }
    }

    /// The system's permission question is on screen.
    static ASKING: AtomicBool = AtomicBool::new(false);

    pub(super) fn asking() -> bool {
        ASKING.load(Ordering::SeqCst)
    }

    fn refused(status: CLAuthorizationStatus) -> bool {
        status == CLAuthorizationStatus::Denied || status == CLAuthorizationStatus::Restricted
    }

    thread_local! {
        // Core Location keeps only a weak delegate and stops when its manager
        // is released, so both live here, on the main thread, for the app's
        // lifetime.
        static ACTIVE: RefCell<Option<(Retained<CLLocationManager>, Retained<LocationDelegate>)>> =
            const { RefCell::new(None) };
    }

    pub(super) fn services_enabled() -> bool {
        unsafe { CLLocationManager::locationServicesEnabled_class() }
    }

    fn new_manager(
        mtm: MainThreadMarker,
    ) -> (Retained<CLLocationManager>, Retained<LocationDelegate>) {
        let delegate = LocationDelegate::new(mtm);
        let manager = unsafe { CLLocationManager::new() };
        unsafe {
            manager.setDesiredAccuracy(kCLLocationAccuracyBest);
            manager.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        }
        (manager, delegate)
    }

    /// Keep updating while following. On iOS updates then go on in the
    /// background (the status bar shows it) and never pause on their own.
    pub(super) fn follow(on: bool) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            let (manager, delegate) = active.get_or_insert_with(|| new_manager(mtm));
            // Core Location throws, ending the app, when background updates
            // are asked for by a build without the `location` background mode.
            #[cfg(target_os = "ios")]
            if background_mode_declared() {
                unsafe {
                    manager.setAllowsBackgroundLocationUpdates(on);
                    manager.setShowsBackgroundLocationIndicator(on);
                    manager.setPausesLocationUpdatesAutomatically(!on);
                }
            }
            let status = unsafe { manager.authorizationStatus() };
            // Permission is asked by the page's first request, not here.
            if on
                && status != CLAuthorizationStatus::NotDetermined
                && !refused(status)
                && !delegate.ivars().updating.replace(true)
            {
                unsafe { manager.startUpdatingLocation() };
            }
        });
    }

    #[cfg(target_os = "ios")]
    fn background_mode_declared() -> bool {
        use objc2_foundation::{NSBundle, NSString};
        let key = NSString::from_str("UIBackgroundModes");
        let Some(modes) = NSBundle::mainBundle().objectForInfoDictionaryKey(&key) else {
            return false;
        };
        let Ok(modes) = modes.downcast::<NSArray>() else {
            return false;
        };
        modes.iter().any(|mode| {
            mode.downcast_ref::<NSString>()
                .is_some_and(|mode| mode.to_string() == "location")
        })
    }

    pub(super) fn request(reply: Reply) {
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = reply.send(Err(UNAVAILABLE.to_string()));
            return;
        };
        ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            let (manager, delegate) = active.get_or_insert_with(|| new_manager(mtm));
            if let Some((fix, at)) = delegate.ivars().last.get() {
                if at.elapsed() < FRESH && delegate.ivars().updating.get() {
                    let _ = reply.send(Ok(fix));
                    return;
                }
            }
            delegate.ivars().waiting.borrow_mut().push(reply);
            if delegate.ivars().updating.get() {
                // Standing still sends no updates; starting again makes Core
                // Location report where the device is now.
                delegate.halt(manager);
            }
            delegate.advance(manager);
        });
    }

    pub(super) fn stop() {
        ACTIVE.with(|active| {
            if let Some((manager, delegate)) = active.borrow().as_ref() {
                delegate.halt(manager);
                delegate.ivars().last.set(None);
                delegate.answer(Err(UNAVAILABLE.to_string()));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_core_location_fields_are_left_out() {
        let fix = fix_from_parts(52.52, 13.405, 12.0, 34.0, -1.0, -1.0, -1.0).unwrap();
        assert_eq!(
            fix,
            DeviceFix {
                latitude: 52.52,
                longitude: 13.405,
                altitude: None,
                speed: None,
                bearing: None,
                accuracy: 12.0,
            }
        );
        let moving = fix_from_parts(52.52, 13.405, 5.0, 34.0, 3.0, 1.5, 270.0).unwrap();
        assert_eq!(moving.altitude, Some(34.0));
        assert_eq!(moving.speed, Some(1.5));
        assert_eq!(moving.bearing, Some(270.0));
    }

    #[test]
    fn android_fixes_leave_out_missing_fields() {
        *LATEST.lock().unwrap() = None;
        remember_android_fix(52.52, 13.405, 8.0, f64::NAN, f64::NAN, 90.0);
        let fix = fresh_fix().unwrap();
        assert_eq!(
            (fix.altitude, fix.speed, fix.bearing),
            (None, None, Some(90.0))
        );
        remember_android_fix(f64::NAN, 13.405, 8.0, 0.0, 0.0, 0.0);
        assert_eq!(fresh_fix(), Some(fix));
    }

    #[test]
    fn a_fix_without_a_usable_position_is_refused() {
        assert!(fix_from_parts(52.52, 13.405, -1.0, 0.0, 0.0, 0.0, 0.0).is_none());
        assert!(fix_from_parts(f64::NAN, 13.405, 5.0, 0.0, 0.0, 0.0, 0.0).is_none());
        assert!(fix_from_parts(91.0, 13.405, 5.0, 0.0, 0.0, 0.0, 0.0).is_none());
    }

    #[test]
    fn errors_serialize_as_bare_codes_and_fixes_skip_missing_fields() {
        let json =
            serde_json::to_value(fix_from_parts(1.0, 2.0, 3.0, 0.0, 0.0, -1.0, -1.0).unwrap())
                .unwrap();
        assert_eq!(
            json,
            serde_json::json!({"latitude": 1.0, "longitude": 2.0, "accuracy": 3.0})
        );
        for code in [DENIED, UNAVAILABLE, TIMEOUT, UNSUPPORTED] {
            assert!(code.chars().all(|c| c.is_ascii_lowercase()));
        }
    }
}
