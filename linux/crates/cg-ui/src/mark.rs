//! Cloudglide's mark. Its seven strokes stand up into a level meter while the user speaks and
//! form a turning ring while the assistant works.

use rune::{Color, Path, Shape};
use std::f32::consts::PI;

/// The mark's strokes in a square of 100: left, top and height. Each is 15 wide.
const STROKES: [(f32, f32, f32); 7] = [
    (5.0, 29.0, 42.0),
    (24.0, 11.0, 78.0),
    (43.0, 3.0, 94.0),
    (62.0, 9.0, 30.0),
    (62.0, 61.0, 30.0),
    (81.0, 23.0, 16.0),
    (81.0, 61.0, 16.0),
];
const TILT: f32 = 22.0 * PI / 180.0;
/// The meter's bars in silence.
const QUIET: [f32; 7] = [5.0, 7.5, 11.0, 14.0, 11.0, 7.5, 5.0];

/// The side of the square the moving mark is drawn in.
pub const SIZE: f32 = 64.0;

/// The still mark, filling a square of `side`.
pub fn still(side: f32, color: Color) -> Shape {
    let scale = side / 100.0;
    let capsules = STROKES.iter().map(|&(x, y, height)| {
        let [x, y] = turned([x + 7.5 - 50.0, y + height / 2.0 - 50.0], TILT);
        let middle = [side / 2.0 + x * scale, side / 2.0 + y * scale];
        (middle, height * scale / 2.0, 7.5 * scale, TILT)
    });
    draw(capsules, color)
}

/// The still mark in white, as RGBA rows for a square of `side` pixels.
pub fn pixels(side: u32) -> Vec<u8> {
    let scale = side as f32 / 100.0;
    let middle = side as f32 / 2.0;
    let coverage = |x: f32, y: f32| {
        // Straightens the picture instead of tilting the strokes.
        let [x, y] = turned([x - middle, y - middle], -TILT);
        let distance = STROKES.iter().map(|&(left, top, height)| {
            let (from, to) = ((top + 7.5 - 50.0) * scale, (top + height - 7.5 - 50.0) * scale);
            (x - (left + 7.5 - 50.0) * scale).hypot(y - y.clamp(from.min(to), to.max(from))) - 7.5 * scale
        });
        (0.5 - distance.fold(f32::INFINITY, f32::min)).clamp(0.0, 1.0)
    };
    let places = (0..side).flat_map(|y| (0..side).map(move |x| (x as f32 + 0.5, y as f32 + 0.5)));
    places.flat_map(|(x, y)| [255, 255, 255, (coverage(x, y) * 255.0).round() as u8]).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mood {
    #[default]
    Resting,
    Listening,
    Working,
}

/// The moving mark.
#[derive(Debug, Clone)]
pub struct Mark {
    mood: Mood,
    /// How far the strokes stand upright, and how far they have closed into the ring, from 0 to 1.
    upright: f32,
    ring: f32,
    /// How loud each stroke shows. Sound enters in the middle and runs outwards.
    levels: [f32; 7],
    heard: [f32; 7],
    phase: f32,
    angles: [f32; 7],
}

impl Default for Mark {
    fn default() -> Self {
        Self { mood: Mood::Resting, upright: 0.0, ring: 0.0, levels: [0.0; 7], heard: [0.0; 7], phase: 0.0, angles: [TILT; 7] }
    }
}

impl Mark {
    fn turn(&self, index: usize) -> f32 {
        (index as f32 - 3.0) * 2.0 * PI / 7.0 + self.phase
    }

    fn targets(&self) -> [f32; 7] {
        if self.mood == Mood::Working { std::array::from_fn(|i| self.turn(i)) } else { [TILT * (1.0 - self.upright); 7] }
    }

    pub fn set_mood(&mut self, mood: Mood) {
        if mood == Mood::Resting {
            self.heard = [0.0; 7];
        }
        self.mood = mood;
    }

    /// Takes in how loud the user is, from 0 to 1.
    pub fn hear(&mut self, level: f32) {
        let old = self.heard;
        let energy = ((level - 0.045) * 1.45).clamp(0.0, 1.0).sqrt();
        let peak = energy.max(old[3] * 0.75);
        self.heard = [old[1], old[2], old[3], peak, (peak + old[3]) / 2.0, old[4], old[5]];
    }

    /// Moves on by `seconds`. False once there is nothing left to move.
    pub fn step(&mut self, seconds: f32) -> bool {
        let advance = if self.mood == Mood::Working { 0.7 * seconds } else { 0.0 };
        self.phase = (self.phase + advance).rem_euclid(std::f32::consts::TAU);
        let toward = |value: &mut f32, target: f32, speed: f32| {
            *value += (target - *value) * (1.0 - (-seconds * speed).exp());
            if (*value - target).abs() < 0.002 {
                *value = target;
            }
            *value != target
        };
        let mut moves = toward(&mut self.upright, if self.mood == Mood::Resting { 0.0 } else { 1.0 }, 10.0);
        moves |= toward(&mut self.ring, if self.mood == Mood::Working { 1.0 } else { 0.0 }, 9.0);
        for (level, heard) in self.levels.iter_mut().zip(self.heard) {
            moves |= toward(level, heard, 30.0);
        }
        if self.ring == 0.0 {
            self.phase = 0.0;
        }
        // A capsule is unchanged by half a turn. Follow the shortest arc to its new pose.
        let targets = self.targets();
        for (angle, target) in self.angles.iter_mut().zip(targets) {
            let current = *angle + advance;
            let mut error = (target - current + PI / 2.0).rem_euclid(PI) - PI / 2.0;
            moves |= toward(&mut error, 0.0, 9.0);
            *angle = (target - error).rem_euclid(PI);
        }
        moves || self.ring > 0.0
    }

    /// The pose it is moving to, for users who want no motion. Sound does not move the strokes then, and
    /// only the ring turns, which is what says that work goes on.
    pub fn settled(&self) -> Self {
        let pose = |is_there| if is_there { 1.0 } else { 0.0 };
        let mut settled = Self {
            upright: pose(self.mood != Mood::Resting),
            ring: pose(self.mood == Mood::Working),
            levels: [0.0; 7],
            ..self.clone()
        };
        settled.angles = settled.targets();
        settled
    }

    /// How loud the user is, from 0 to 1.
    pub fn loudness(&self) -> f32 {
        self.levels[3]
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// In a square of [`SIZE`].
    pub fn shape(&self, color: Color) -> Shape {
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        let mix = |from: f32, to: f32, t: f32| from + (to - from) * t;
        let spread = self.upright * (2.0 - self.upright);
        let align = ease(((self.upright - 0.32) / 0.68).max(0.0));
        let (tilt, scale) = (TILT * (1.0 - self.upright), 0.29);
        let capsules = STROKES.iter().enumerate().map(|(index, &(x, y, height))| {
            let column = index as f32 - 3.0;
            let (dx, dy) = ((x + 7.5 - 50.0) * scale, (y + height / 2.0 - 50.0) * scale);
            let start = turned([mix(dx, column * 7.5, spread), dy * (1.0 - align)], tilt);
            let radius = mix(15.0 * scale, 5.0, self.upright) / 2.0;
            let loud = mix(QUIET[index], 28.0 - column.abs() * 5.5, self.levels[index]);
            let half = mix(height * scale, loud, align) / 2.0;
            // The row bends into an arc whose ends meet; the ring leans towards the viewer below.
            let turn = self.turn(index);
            let depth = (1.0 + (turn - PI / 2.0).sin()) / 2.0;
            let place = [mix(start[0], 20.0 * turn.sin(), self.ring), mix(start[1], -17.0 * turn.cos(), self.ring)];
            (
                [SIZE / 2.0 + place[0], SIZE / 2.0 + place[1]],
                mix(half, 5.0 + 3.0 * depth, self.ring),
                mix(radius, 2.2 + depth, self.ring),
                self.angles[index],
            )
        });
        draw(capsules, color)
    }
}

/// Fills capsules given as middle, half length, radius and angle.
fn draw(capsules: impl Iterator<Item = ([f32; 2], f32, f32, f32)>, color: Color) -> Shape {
    capsules.fold(Shape::new(), |shape, ([x, y], half, radius, angle)| {
        let reach = (half - radius).max(0.01);
        let [ax, ay] = turned([0.0, -reach], angle);
        shape.stroke_path(
            &Path::new().move_to([x + ax, y + ay]).line_to([x - ax, y - ay]),
            2.0 * radius,
            rune::LineCap::Round,
            color,
        )
    })
}

fn turned([x, y]: [f32; 2], angle: f32) -> [f32; 2] {
    let (sin, cos) = angle.sin_cos();
    [x * cos - y * sin, x * sin + y * cos]
}
