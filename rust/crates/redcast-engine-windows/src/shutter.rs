//! How long the camera exposes each picture.
//!
//! In a dim room a webcam on automatic exposes longer than one picture at 30 fps allows: the rate halves and everything
//! that moves is smeared, and no matting network can cut a smeared hand cleanly. Windows lets a program tell the camera
//! to keep its rate, or to use a fixed short exposure. The camera remembers these settings after the program closes, so
//! what was found is put back at the end.

use windows::core::Interface;
use windows::Win32::Media::DirectShow::{
    CameraControl_Exposure, CameraControl_Flags_Auto, CameraControl_Flags_Manual, IAMCameraControl,
};
use windows::Win32::Media::MediaFoundation::IMFMediaSource;

/// `KSPROPERTY_CAMERACONTROL_AUTO_EXPOSURE_PRIORITY`: 1 = the camera may lower its rate to expose longer.
const AUTO_EXPOSURE_PRIORITY: i32 = 19;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shutter {
    /// the camera decides, also about its rate
    Auto = 0,
    /// automatic exposure, but never longer than the rate allows
    Steady = 1,
    /// a fixed exposure of about 1/60 s
    Fast = 2,
}

impl Shutter {
    /// The value of `/video/shutter`.
    pub fn from_setting(s: &str) -> Shutter {
        match s {
            "steady" => Shutter::Steady,
            "fast" => Shutter::Fast,
            _ => Shutter::Auto,
        }
    }

    pub fn from_index(i: u8) -> Shutter {
        match i {
            1 => Shutter::Steady,
            2 => Shutter::Fast,
            _ => Shutter::Auto,
        }
    }
}

/// Finds out when the camera, on automatic, gives clearly fewer pictures than it was asked for. It counts what the camera
/// delivers, not what the engine finishes: a busy GPU must not be blamed on the light.
#[derive(Default)]
pub struct RateWatch {
    /// seconds left before counting starts: a camera needs a moment to open and to find its exposure
    settling: f64,
    seconds: f64,
    pictures: u64,
    slow: u32,
    done: bool,
}

impl RateWatch {
    pub fn new() -> RateWatch {
        RateWatch {
            settling: 4.0,
            ..Default::default()
        }
    }

    /// `pictures` came in the last `dt` seconds. Returns the rate, once, when it stayed low in two stretches of 3 s in a row.
    pub fn look(&mut self, dt: f64, pictures: u64, asked: f64) -> Option<i64> {
        if self.done {
            return None;
        }
        if dt > 3.0 {
            *self = RateWatch::new(); // the PC slept or hung: this says nothing about the camera
            return None;
        }
        if self.settling > 0.0 {
            self.settling -= dt;
            return None;
        }
        self.seconds += dt;
        self.pictures += pictures;
        if self.seconds < 3.0 {
            return None;
        }
        let rate = self.pictures as f64 / self.seconds;
        (self.seconds, self.pictures) = (0.0, 0);
        // no picture at all is a broken camera, not a dark room
        self.slow = if rate >= 1.0 && rate < 0.85 * asked {
            self.slow + 1
        } else {
            0
        };
        self.done = self.slow >= 2;
        self.done.then_some(rate.round() as i64)
    }
}

/// The value nearest to 1/60 s the camera offers. The unit is a power of two: -6 is 1/64 s.
fn fast_exposure(min: i32, max: i32, step: i32) -> i32 {
    let step = step.max(1);
    let v = (-6i32).clamp(min, max.max(min));
    min + (v - min) / step * step
}

pub struct Control {
    camera: IAMCameraControl,
    /// (value, flags) of the exposure and of the priority when the camera was opened
    exposure: Option<(i32, i32)>,
    priority: Option<(i32, i32)>,
    now: Shutter,
}

impl Control {
    /// `None` when the camera has no such controls (network cameras, virtual cameras).
    pub fn open(source: &IMFMediaSource) -> Option<Control> {
        let camera: IAMCameraControl = source.cast().ok()?;
        let get = |p: i32| {
            let (mut v, mut f) = (0, 0);
            unsafe { camera.Get(p, &mut v, &mut f) }
                .ok()
                .map(|()| (v, f))
        };
        let (exposure, priority) = (get(CameraControl_Exposure.0), get(AUTO_EXPOSURE_PRIORITY));
        Some(Control {
            camera,
            exposure,
            priority,
            now: Shutter::Auto,
        })
    }

    /// The camera can be told to keep its rate, which is what [`Shutter::Steady`] does.
    pub fn can_hold_rate(&self) -> bool {
        self.priority.is_some()
    }

    fn set(&self, property: i32, value: i32, flags: i32) -> Result<(), String> {
        unsafe { self.camera.Set(property, value, flags) }.map_err(|e| e.message())
    }

    pub fn apply(&mut self, wanted: Shutter) -> Result<(), String> {
        if wanted == self.now {
            return Ok(());
        }
        self.now = wanted;
        let (auto, manual) = (CameraControl_Flags_Auto.0, CameraControl_Flags_Manual.0);
        let last = self.exposure.map_or(-5, |(v, _)| v);
        match wanted {
            Shutter::Auto => {
                self.restore();
                Ok(())
            }
            Shutter::Steady => {
                self.set(CameraControl_Exposure.0, last, auto)?;
                self.set(AUTO_EXPOSURE_PRIORITY, 0, manual)
            }
            Shutter::Fast => {
                let (mut min, mut max, mut step, mut def, mut caps) = (0, 0, 0, 0, 0);
                unsafe {
                    self.camera.GetRange(
                        CameraControl_Exposure.0,
                        &mut min,
                        &mut max,
                        &mut step,
                        &mut def,
                        &mut caps,
                    )
                }
                .map_err(|e| e.message())?;
                // not every camera has the priority; a fixed exposure keeps the rate without it
                let _ = self.set(AUTO_EXPOSURE_PRIORITY, 0, manual);
                self.set(
                    CameraControl_Exposure.0,
                    fast_exposure(min, max, step),
                    manual,
                )
            }
        }
    }

    /// Put back what was there when the camera was opened.
    fn restore(&self) {
        if let Some((v, f)) = self.priority {
            let _ = self.set(AUTO_EXPOSURE_PRIORITY, v, f);
        }
        if let Some((v, f)) = self.exposure {
            let _ = self.set(CameraControl_Exposure.0, v, f);
        }
    }

    /// For the bench: what the camera reports now.
    pub fn describe(&self) -> String {
        let get = |p: i32| {
            let (mut v, mut f) = (0, 0);
            match unsafe { self.camera.Get(p, &mut v, &mut f) } {
                Ok(()) => format!("{v} (flags {f})"),
                Err(e) => e.message(),
            }
        };
        format!(
            "exposure {} | priority {}",
            get(CameraControl_Exposure.0),
            get(AUTO_EXPOSURE_PRIORITY)
        )
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        if self.now != Shutter::Auto {
            self.restore();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rate that is reported when the camera gives `rate` pictures/s for 30 s, and how often.
    fn told(watch: &mut RateWatch, rate: u64, asked: f64) -> Vec<i64> {
        (0..30)
            .filter_map(|_| watch.look(1.0, rate, asked))
            .collect()
    }

    #[test]
    fn a_slow_camera_is_reported_once_and_a_good_one_never() {
        assert_eq!(told(&mut RateWatch::new(), 15, 30.0), [15]); // C922 in a dim room
        assert_eq!(told(&mut RateWatch::new(), 24, 30.0), [24]);
        assert!(told(&mut RateWatch::new(), 28, 30.0).is_empty());
        assert!(told(&mut RateWatch::new(), 15, 15.0).is_empty()); // it was asked for 15
        assert!(told(&mut RateWatch::new(), 0, 30.0).is_empty()); // broken, not dark
    }

    #[test]
    fn a_short_stop_or_a_sleeping_pc_is_not_a_slow_camera() {
        let mut w = RateWatch::new();
        assert!(told(&mut w, 30, 30.0).is_empty());
        assert_eq!(w.look(2.5, 5, 30.0), None);
        assert!(told(&mut w, 30, 30.0).is_empty());
        assert_eq!(w.look(3600.0, 5, 30.0), None);
        assert!(told(&mut w, 30, 30.0).is_empty());
    }

    #[test]
    fn the_fast_exposure_stays_inside_what_the_camera_offers() {
        assert_eq!(fast_exposure(-11, -2, 1), -6);
        assert_eq!(fast_exposure(-5, -1, 1), -5);
        assert_eq!(fast_exposure(-13, -8, 1), -8);
        assert_eq!(fast_exposure(-11, -2, 2), -7);
    }
}
