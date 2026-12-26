// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A Workbench-style free camera in the map frame (x east, y north, z up, metres, `f64`).

use glam::{DVec2, DVec3, Mat4};

use crate::gpu::NEAR_M;

/// Degrees of turn per pixel of mouse movement.
const LOOK_DEG_PER_PX: f64 = 0.15;
/// The pitch is limited to this many degrees up or down.
const MAX_PITCH_DEG: f64 = 89.0;
/// Pan and fly speeds never drop below this "height" in metres, so that a camera close to the ground still moves.
const MIN_SPEED_HEIGHT: f64 = 10.0;
/// One wheel step moves the camera this fraction of the way to the point.
const DOLLY_STEP: f64 = 0.15;
/// A wheel zoom does not bring the camera closer than this many metres to the point.
const MIN_DOLLY_DISTANCE: f64 = 2.0;
/// The camera is kept at least this many metres above the ground below it.
const MIN_CLEARANCE: f64 = 1.5;
/// The pitch of the four side presets, in degrees.
const SIDE_PITCH_DEG: f64 = 35.0;

/// A half-line: where it starts and the unit direction it follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    /// Start of the ray.
    pub origin: DVec3,
    /// Unit direction.
    pub dir: DVec3,
}

/// The terrain as the camera needs it: heights below the camera and the first hit of a ray.
pub trait Ground {
    /// Height of the ground at the map position `x`, `y` in metres.
    fn height(&self, x: f64, y: f64) -> f64;
    /// The first point where `ray` meets the ground, or `None` when it hits nothing.
    fn pick(&self, ray: &Ray) -> Option<DVec3>;
}

/// One of the default views: from above, or from one of the four sides.
///
/// A side names where the camera stands, not where it looks: [`ViewPreset::North`] stands north of the map and
/// looks south.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    /// Straight down, north up.
    Above,
    /// From the north, looking south.
    North,
    /// From the east, looking west.
    East,
    /// From the south, looking north.
    South,
    /// From the west, looking east.
    West,
}

impl ViewPreset {
    /// The heading the camera looks along, clockwise from north, and its elevation, both in radians.
    fn heading(self) -> (f64, f64) {
        let side = -SIDE_PITCH_DEG.to_radians();
        match self {
            Self::Above => (0.0, -MAX_PITCH_DEG.to_radians()),
            Self::North => (std::f64::consts::PI, side),
            Self::East => (-std::f64::consts::FRAC_PI_2, side),
            Self::South => (0.0, side),
            Self::West => (std::f64::consts::FRAC_PI_2, side),
        }
    }
}

/// One input to the camera. Pixel values are mouse movement; `dt` is in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraInput {
    /// Turn in place (right mouse button).
    Look {
        /// Horizontal movement in pixels, right is positive.
        dx: f64,
        /// Vertical movement in pixels, down is positive.
        dy: f64,
    },
    /// Move in the camera plane (middle mouse button); the world follows the mouse.
    Pan {
        /// Horizontal movement in pixels.
        dx: f64,
        /// Vertical movement in pixels.
        dy: f64,
    },
    /// Turn round `pivot`, keeping the distance to it.
    Orbit {
        /// The point to turn round.
        pivot: DVec3,
        /// Horizontal movement in pixels.
        dx: f64,
        /// Vertical movement in pixels.
        dy: f64,
    },
    /// Move towards (or away from) a point with the wheel.
    Dolly {
        /// The point under the mouse.
        towards: DVec3,
        /// Wheel steps, positive moves closer.
        steps: f64,
    },
    /// Fly (WASD and Q/E); the axes are -1 to 1.
    Fly {
        /// Along the view direction.
        forward: f64,
        /// To the right, level.
        right: f64,
        /// Up (world z).
        up: f64,
        /// Seconds since the last frame.
        dt: f64,
        /// Speed factor, 1 is normal.
        speed: f64,
    },
}

/// The view point and direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Position in metres.
    pub eye: DVec3,
    /// Heading in radians, clockwise from north.
    pub yaw: f64,
    /// Elevation in radians; negative looks down. Limited to plus or minus 89 degrees.
    pub pitch: f64,
    /// Vertical field of view in radians.
    pub fov_y: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            eye: DVec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 60.0_f64.to_radians(),
        }
    }
}

impl Camera {
    /// The unit vector the camera looks along.
    #[must_use]
    pub fn direction(&self) -> DVec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        DVec3::new(cp * sy, cp * cy, sp)
    }

    /// The unit vector to the right of the view, level.
    #[must_use]
    pub fn right(&self) -> DVec3 {
        let (sy, cy) = self.yaw.sin_cos();
        DVec3::new(cy, -sy, 0.0)
    }

    /// The unit vector up on the screen.
    #[must_use]
    pub fn up(&self) -> DVec3 {
        self.right().cross(self.direction())
    }

    /// View and projection in one matrix for the GPU: reverse-Z (near is 1, far is 0, depth 0 to 1), and **relative to
    /// the eye**: the caller subtracts [`Camera::eye`] from world positions in `f64` before converting to `f32`, so
    /// that large maps keep their precision.
    #[must_use]
    pub fn view_proj(&self, aspect: f64, near: f64, far: f64) -> Mat4 {
        // The view only rotates: the eye is the origin of the frame the caller works in.
        let view = glam::camera::rh::view::look_to_mat4(
            glam::Vec3::ZERO,
            self.direction().as_vec3(),
            glam::Vec3::Z,
        );
        // Swapping near and far in the projection gives reverse-Z. Depth 0 to 1, y up: the wgpu clip space.
        let proj = glam::camera::rh::proj::directx::perspective(
            to_f32(self.fov_y),
            to_f32(aspect),
            to_f32(far),
            to_f32(near),
        );
        proj * view
    }

    /// The ray through the screen point `ndc` (x right, y up, both -1 to 1).
    #[must_use]
    pub fn ray(&self, ndc: DVec2, aspect: f64) -> Ray {
        let half = (self.fov_y / 2.0).tan();
        let dir =
            self.direction() + self.right() * (ndc.x * half * aspect) + self.up() * (ndc.y * half);
        Ray {
            origin: self.eye,
            dir: dir.normalize_or_zero(),
        }
    }

    /// As [`Camera::ray`], but from where the picture begins: what is nearer to the eye is not drawn, so it is not under the
    /// pointer either.
    #[must_use]
    pub fn seen_ray(&self, ndc: DVec2, aspect: f64) -> Ray {
        let ray = self.ray(ndc, aspect);
        // the picture begins at a depth, which is reached later beside the middle
        let begin = NEAR_M / ray.dir.dot(self.direction());
        if !begin.is_finite() {
            return ray;
        }
        Ray {
            origin: ray.origin + ray.dir * begin,
            ..ray
        }
    }

    /// Applies one input. Input that is not finite is ignored. Afterwards the eye is at least 1.5 m above `ground`.
    pub fn apply(&mut self, input: CameraInput, ground: &dyn Ground) {
        if !input_is_finite(&input) {
            return;
        }
        let height = (self.eye.z - ground.height(self.eye.x, self.eye.y)).max(MIN_SPEED_HEIGHT);
        match input {
            CameraInput::Look { dx, dy } => self.turn(dx, dy),
            CameraInput::Pan { dx, dy } => {
                let scale = height / 100.0;
                self.eye += (-self.right() * dx + self.up() * dy) * scale;
            }
            CameraInput::Orbit { pivot, dx, dy } => {
                let dist = (self.eye - pivot).length();
                self.turn(dx, dy);
                self.eye = pivot - self.direction() * dist;
            }
            CameraInput::Dolly { towards, steps } => {
                let offset = towards - self.eye;
                let dist = offset.length();
                if dist > 0.0 {
                    let mut new = dist * (1.0 - DOLLY_STEP).powf(steps);
                    if steps > 0.0 {
                        new = new.max(MIN_DOLLY_DISTANCE.min(dist));
                    }
                    self.eye = towards - offset / dist * new;
                }
            }
            CameraInput::Fly {
                forward,
                right,
                up,
                dt,
                speed,
            } => {
                let step = dt * speed * height;
                self.eye +=
                    (self.direction() * forward + self.right() * right + DVec3::Z * up) * step;
            }
        }
        self.keep_above(ground);
    }

    /// A camera that shows the whole box `bounds` (map metres, z = height) from `preset`.
    ///
    /// The four side views look across the map at 35 degrees down, the view from above looks almost straight down
    /// (89 degrees) with north up. Afterwards the eye is above `ground`, like after every input.
    #[must_use]
    pub fn preset(preset: ViewPreset, bounds: (DVec3, DVec3), ground: &dyn Ground) -> Self {
        let (yaw, pitch) = preset.heading();
        let mut cam = Self {
            yaw,
            pitch,
            ..Self::default()
        };
        cam.frame(bounds);
        cam.keep_above(ground);
        cam
    }

    /// A camera that looks at `center` from the south at 45 degrees pitch, far enough away for `span_m` metres of
    /// ground to fit across the field of view.
    #[must_use]
    pub fn from_focus(center: (f64, f64), span_m: f64, ground: &dyn Ground) -> Self {
        let mut cam = Self {
            yaw: 0.0,
            pitch: -45.0_f64.to_radians(),
            ..Self::default()
        };
        let target = DVec3::new(center.0, center.1, ground.height(center.0, center.1));
        let dist = distance_for_span(span_m, cam.fov_y);
        cam.eye = target - cam.direction() * dist;
        cam.keep_above(ground);
        cam
    }

    /// The ground point at the centre of the screen and the span the view covers there (the inverse of
    /// [`Camera::from_focus`]). When the centre looks at the sky the point is found on the ground below the
    /// horizon-level direction instead.
    #[must_use]
    pub fn focus(&self, ground: &dyn Ground) -> ((f64, f64), f64) {
        let ray = self.ray(DVec2::ZERO, 1.0);
        let hit = ground.pick(&ray).unwrap_or_else(|| {
            let level = DVec3::new(ray.dir.x, ray.dir.y, 0.0).normalize_or_zero();
            let ahead =
                self.eye + level * (self.eye.z - ground.height(self.eye.x, self.eye.y)).max(100.0);
            DVec3::new(ahead.x, ahead.y, ground.height(ahead.x, ahead.y))
        });
        let dist = (hit - self.eye).length();
        ((hit.x, hit.y), 2.0 * dist * (self.fov_y / 2.0).tan())
    }

    /// Moves back along the current direction until the box `(min, max)` fits the view (by its bounding sphere).
    pub fn frame(&mut self, bounds: (DVec3, DVec3)) {
        let (lo, hi) = bounds;
        let centre = (lo + hi) / 2.0;
        let radius = (hi - lo).length() / 2.0;
        if !centre.is_finite() || !radius.is_finite() {
            return;
        }
        let dist = (radius / (self.fov_y / 2.0).sin()).max(MIN_DOLLY_DISTANCE);
        self.eye = centre - self.direction() * dist;
    }

    fn turn(&mut self, dx: f64, dy: f64) {
        let limit = MAX_PITCH_DEG.to_radians();
        self.yaw =
            (self.yaw + (dx * LOOK_DEG_PER_PX).to_radians()).rem_euclid(std::f64::consts::TAU);
        // Wrap to -pi..pi so that a turn of +15 degrees reads as +15 degrees.
        if self.yaw > std::f64::consts::PI {
            self.yaw -= std::f64::consts::TAU;
        }
        self.pitch = (self.pitch - (dy * LOOK_DEG_PER_PX).to_radians()).clamp(-limit, limit);
    }

    fn keep_above(&mut self, ground: &dyn Ground) {
        let floor = ground.height(self.eye.x, self.eye.y) + MIN_CLEARANCE;
        // A ground that answers NaN leaves the eye where it is.
        if floor.is_finite() && self.eye.z < floor {
            self.eye.z = floor;
        }
    }
}

/// The GPU matrix is `f32`; the narrowing is the point of the conversion.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the GPU takes f32; values are view parameters"
)]
fn to_f32(v: f64) -> f32 {
    v as f32
}

fn distance_for_span(span_m: f64, fov_y: f64) -> f64 {
    span_m.max(1.0) / (2.0 * (fov_y / 2.0).tan())
}

fn input_is_finite(input: &CameraInput) -> bool {
    match *input {
        CameraInput::Look { dx, dy } | CameraInput::Pan { dx, dy } => {
            dx.is_finite() && dy.is_finite()
        }
        CameraInput::Orbit { pivot, dx, dy } => {
            pivot.is_finite() && dx.is_finite() && dy.is_finite()
        }
        CameraInput::Dolly { towards, steps } => towards.is_finite() && steps.is_finite(),
        CameraInput::Fly {
            forward,
            right,
            up,
            dt,
            speed,
        } => [forward, right, up, dt, speed]
            .iter()
            .all(|v| v.is_finite()),
    }
}
