//! A memory of the room, to clean the matte around moving hands.
//!
//! RVM works on a small copy of the picture: between fast fingers it keeps pieces of the wall, and it drops finger tips
//! that are smeared by the movement. The camera stands still, so what the room looks like behind the hand was visible a
//! moment before. Where that is known, the matte is corrected with it:
//!   * a pixel that still looks like the remembered room IS the room;
//!   * otherwise the pixel is a mix of the remembered room and the person's colour nearby, and the mix is the alpha.
//!     The room's share is taken out of the colour, so a smeared finger does not carry the old wall with it.
//!
//! Only pixels near the outline that showed the room in the last seconds are touched. The decisions that need a
//! neighbourhood are made on small copies; the pixels are done in tiles, only where there is something to do.

use crate::effects::{box_blur_plane, max_filter, sigmoid, Edge};
use std::sync::Mutex;

/// Side of a grid cell in pixels.
const CELL: usize = 4;
/// Side of a tile in pixels (whole cells).
const TILE: usize = 80;
/// Threads for the tiles.
const WORKERS: usize = 8;
/// How long a remembered pixel is used after it was last seen, in seconds, and how long it fades before that.
const KEEP: f32 = 5.0;
const FADE: f32 = 0.7;
/// The person is taken away only where the room was visible less than this long ago (full effect, none), in seconds: a
/// hand passes, a head stays.
const MOMENT: (f32, f32) = (0.3, 0.6);
/// A remembered pixel that never fits any more is replaced after this long: something in the room was moved.
const STALE: f32 = 3.0;
/// Neighbourhood, in half-size pixels, that helps a pixel whose room colour is close to the person's, and how close that is (squared).
const AROUND: usize = 2;
/// How far from the solid part of the person their colour is still used, in cells: a smeared finger is long.
const FAR: usize = 28;
const WEAK: f32 = 80.0 * 80.0;
/// Neighbourhood in which the texture of the room is looked for, in half-size pixels.
const TEXTURE: usize = 6;
/// Half the side of the smallest patch that may be added to the person, in half-size pixels (10 pixels across: a window bar
/// is thinner, a finger is not).
const PATCH: usize = 2;
/// Largest colour difference (0..255) that is still the same room for the memory.
const SAME_ROOM: f32 = 25.0;

type Rgb = [f32; 3];

/// The ends of the mix are never quite 0 and 1 (noise, shadow): both are pulled in a little.
fn stretch(t: f32) -> f32 {
    ((t - 0.08) / 0.84).clamp(0.0, 1.0)
}

fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn apart(a: &Rgb, b: &Rgb) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max)
}

/// The edge curve of the settings and its inverse, so that the later refinement gives back exactly the alpha wanted.
struct Curve {
    k: f32,
    mid: f32,
    s0: f32,
    s1: f32,
}

impl Curve {
    fn new(e: &Edge) -> Curve {
        let k = e.strength.max(0.1);
        Curve {
            k,
            mid: e.midpoint,
            s0: sigmoid(-k * e.midpoint),
            s1: sigmoid(k * (1.0 - e.midpoint)),
        }
    }
    fn apply(&self, a: f32) -> f32 {
        if a <= 0.0 || a >= 1.0 {
            return a.clamp(0.0, 1.0); // most pixels: both ends stay where they are
        }
        ((sigmoid(self.k * (a - self.mid)) - self.s0) / (self.s1 - self.s0).max(1e-6))
            .clamp(0.0, 1.0)
    }
    fn invert(&self, a: f32) -> f32 {
        if a <= 0.0 || a >= 1.0 {
            return a.clamp(0.0, 1.0);
        }
        let s = (self.s0 + a.clamp(0.0, 1.0) * (self.s1 - self.s0)).clamp(1e-6, 1.0 - 1e-6);
        (self.mid + (s / (1.0 - s)).ln() / self.k).clamp(0.0, 1.0)
    }
}

/// What the grid says about every cell for this picture.
struct Plan {
    /// 0..1: the room behind this cell is known and the outline is near
    usable: Vec<f32>,
    /// the colour of the person nearby
    person: [Vec<f32>; 3],
    /// 0..1: there is a person nearby to take the colour from
    known: Vec<f32>,
    /// 0..1: that colour is bright enough to be recognised
    colourful: Vec<f32>,
    /// 0..1: the room was seen here a moment ago, as between moving fingers
    moment: Vec<f32>,
    /// 0..1: the person has nothing of the room's colour here, so the colour alone proves that it is room
    foreign: Vec<f32>,
    /// something to do here: not simply room that the network already sees as room
    busy: Vec<bool>,
}

#[derive(Default)]
pub struct Room {
    size: (usize, usize),
    picture: Vec<Rgb>,
    /// pictures in which the cell was seen, and seconds since the last one
    seen: Vec<u16>,
    age: Vec<f32>,
    /// how much of the person has which colour
    colours: Vec<f32>,
}

/// The part `[x0, x1) x [y0, y1)` of a grid, enlarged `scale` times (bilinear). `cells` gives the value at (x, y).
fn enlarge(
    cells: impl Fn(usize, usize) -> f32,
    (gw, gh): (usize, usize),
    scale: usize,
    (x0, y0, x1, y1): (usize, usize, usize, usize),
) -> Vec<f32> {
    let place = |p: usize, n: usize| {
        let f = ((p as f32 + 0.5) / scale as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let i = f as usize;
        (i, (i + 1).min(n - 1), f - i as f32)
    };
    let first = place(x0, gw).0;
    let last = place(x1 - 1, gw).1;
    let columns: Vec<_> = (x0..x1)
        .map(|x| {
            let (a, b, t) = place(x, gw);
            (a - first, b - first, t)
        })
        .collect();
    let mut row = vec![0.0f32; last - first + 1];
    let mut out = Vec::with_capacity((x1 - x0) * (y1 - y0));
    for y in y0..y1 {
        let (a, b, t) = place(y, gh);
        for (i, v) in row.iter_mut().enumerate() {
            *v = cells(first + i, a) * (1.0 - t) + cells(first + i, b) * t;
        }
        out.extend(
            columns
                .iter()
                .map(|(a, b, t)| row[*a] * (1.0 - t) + row[*b] * t),
        );
    }
    out
}

/// The colours are counted in cubes of this many steps per channel.
const BINS: usize = 8;

fn colour_bin(c: &Rgb) -> usize {
    c.iter().fold(0, |b, v| {
        b * BINS + ((*v as usize) * BINS / 256).min(BINS - 1)
    })
}

/// What is counted in a cube and in the ones that touch it.
fn around_bin(colours: &[f32], bin: usize) -> f32 {
    let at = [bin / BINS / BINS, bin / BINS % BINS, bin % BINS];
    let range = |i: usize| at[i].saturating_sub(1)..=(at[i] + 1).min(BINS - 1);
    let mut sum = 0.0;
    for r in range(0) {
        for g in range(1) {
            for b in range(2) {
                sum += colours[(r * BINS + g) * BINS + b];
            }
        }
    }
    sum
}

/// Every cell that can be reached from `start` over cells that are `open`, `start` included. `seen` marks them.
fn flood(
    start: Vec<usize>,
    seen: &mut [bool],
    open: impl Fn(usize) -> bool,
    gw: usize,
    gh: usize,
) -> Vec<usize> {
    let mut cells = start;
    let mut next = 0;
    while next < cells.len() {
        let (x, y) = (cells[next] % gw, cells[next] / gw);
        next += 1;
        for ny in y.saturating_sub(1)..(y + 2).min(gh) {
            for nx in x.saturating_sub(1)..(x + 2).min(gw) {
                let g = ny * gw + nx;
                if !seen[g] && open(g) {
                    seen[g] = true;
                    cells.push(g);
                }
            }
        }
    }
    cells
}

impl Room {
    fn reset(&mut self, w: usize, h: usize) {
        let cells = w.div_ceil(CELL) * h.div_ceil(CELL);
        self.size = (w, h);
        self.picture = vec![[0.0; 3]; w * h];
        self.seen = vec![0; cells];
        self.age = vec![f32::MAX / 2.0; cells];
        self.colours = vec![0.0; BINS * BINS * BINS];
    }

    /// Correct `alpha` and the edge colours `fgr` of the picture `rgba`, then learn from it. `dt` is the time since the
    /// picture before, in seconds.
    pub fn clean(
        &mut self,
        rgba: &[u8],
        alpha: &mut [f32],
        fgr: &mut [u8],
        (w, h): (usize, usize),
        edge: &Edge,
        dt: f32,
    ) {
        if self.size != (w, h) {
            self.reset(w, h);
        }
        let (gw, gh) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let n = gw * gh;
        // cell means of the picture, the memory and the matte
        let (mut now, mut was, mut a) = (vec![[0.0f32; 3]; n], vec![[0.0f32; 3]; n], vec![0.0; n]);
        let (memory, matte) = (&self.picture, &*alpha);
        let band = gh.div_ceil(4);
        std::thread::scope(|sc| {
            let rows = now.chunks_mut(band * gw).zip(was.chunks_mut(band * gw));
            for (b, ((now, was), a)) in rows.zip(a.chunks_mut(band * gw)).enumerate() {
                sc.spawn(move || {
                    for g in 0..a.len() {
                        let (gx, gy) = (g % gw, b * band + g / gw);
                        let (mut p, mut m, mut s, mut k) = ([0.0f32; 3], [0.0f32; 3], 0.0, 0.0);
                        for y in (gy * CELL..((gy + 1) * CELL).min(h)).step_by(2) {
                            for x in (gx * CELL..((gx + 1) * CELL).min(w)).step_by(2) {
                                let i = y * w + x;
                                for c in 0..3 {
                                    p[c] += rgba[i * 4 + c] as f32;
                                    m[c] += memory[i][c];
                                }
                                s += matte[i];
                                k += 1.0;
                            }
                        }
                        now[g] = p.map(|v| v / k);
                        was[g] = m.map(|v| v / k);
                        a[g] = s / k;
                    }
                });
            }
        });
        // a loose piece that looks exactly like the room behind it is room, however long the network has held on to it
        let pieces = self.loose_room(&now, &was, &a, gw, gh);
        if !pieces.is_empty() {
            for g in pieces {
                a[g] = 0.0;
                self.cell(g).for_each(|i| alpha[i] = 0.0);
            }
        }
        let (mut tmp, mut buf) = (vec![0.0f32; n], vec![0.0f32; n]);
        // surely room: nothing of the person within two cells
        let person: Vec<f32> = a.iter().map(|v| (*v >= 0.02) as u8 as f32).collect();
        max_filter(&person, gw, gh, 2, &mut tmp, &mut buf);
        let sure: Vec<bool> = buf.iter().map(|v| *v < 0.5).collect();

        // the camera's exposure moves: what is hidden now is moved along with what is visible
        let mut shift = [0.0f32; 3];
        let watched: Vec<usize> = (0..n)
            .filter(|g| sure[*g] && self.seen[*g] >= 3 && self.age[*g] == 0.0)
            .collect();
        // how well the memory describes what is visible now: right after a jump of the exposure it does not, and then a
        // difference is no sign of a person
        let mut trust = 1.0;
        if watched.len() > 200 {
            // not beside the person: a finger that the network lost differs from the room as well
            max_filter(&person, gw, gh, 8, &mut tmp, &mut buf);
            let clear = || watched.iter().filter(|g| buf[**g] < 0.5);
            let off = clear().filter(|g| apart(&now[**g], &was[**g]) > 0.6 * SAME_ROOM);
            trust = 1.0
                - step(
                    0.03,
                    0.10,
                    off.count() as f32 / clear().count().max(1) as f32,
                );
            for (c, s) in shift.iter_mut().enumerate() {
                let mut d: Vec<f32> = watched.iter().map(|g| now[*g][c] - was[*g][c]).collect();
                let mid = d.len() / 2;
                // the visible part is learned at the same rate, so both follow together
                *s = *d.select_nth_unstable_by(mid, f32::total_cmp).1 * LEARN;
            }
            let moved = watched
                .iter()
                .filter(|g| apart(&now[**g], &was[**g]) > SAME_ROOM)
                .count();
            if moved * 10 > watched.len() * 3 {
                self.reset(w, h); // the camera was moved
                self.learn(rgba, &now, &was, &sure, [0.0; 3], dt);
                return;
            }
        }

        if let Some(mut plan) = self.plan(&now, &was, &a, gw, gh) {
            plan.colourful.iter_mut().for_each(|c| *c *= trust);
            plan.foreign.iter_mut().for_each(|c| *c *= trust);
            let before = alpha.to_vec();
            self.fix(rgba, alpha, fgr, edge, &plan);
            self.only_attached(&before, alpha, &a, gw, gh);
        }
        self.learn(rgba, &now, &was, &sure, shift, dt);
    }

    /// The pixels of a cell of the grid.
    fn cell(&self, g: usize) -> impl Iterator<Item = usize> + use<> {
        let (w, h) = self.size;
        let (x, y) = (g % w.div_ceil(CELL) * CELL, g / w.div_ceil(CELL) * CELL);
        (y..(y + CELL).min(h)).flat_map(move |y| (x..(x + CELL).min(w)).map(move |x| y * w + x))
    }

    /// The cells of small pieces of the matte `a` that touch no larger one and look like the remembered room.
    fn loose_room(&self, now: &[Rgb], was: &[Rgb], a: &[f32], gw: usize, gh: usize) -> Vec<usize> {
        let mut seen = vec![false; a.len()];
        let mut pieces = Vec::new();
        for g in 0..a.len() {
            if a[g] >= 0.02 && !seen[g] {
                seen[g] = true;
                pieces.push(flood(vec![g], &mut seen, |g| a[g] >= 0.02, gw, gh));
            }
        }
        let largest = pieces.iter().map(Vec::len).max().unwrap_or(0);
        pieces.retain(|p| {
            let same = |g: &&usize| self.seen[**g] >= 3 && apart(&now[**g], &was[**g]) < SAME_ROOM;
            p.len() * 10 < largest && p.iter().filter(same).count() * 10 >= p.len() * 8
        });
        pieces.concat()
    }

    /// What was added to the matte has to hang together with what the network found; the rest is put back.
    fn only_attached(&self, before: &[f32], alpha: &mut [f32], a: &[f32], gw: usize, gh: usize) {
        let mean = |v: &[f32], g: usize| {
            let (sum, n) = self
                .cell(g)
                .fold((0.0, 0.0), |(s, n), i| (s + v[i], n + 1.0));
            sum / n
        };
        let after: Vec<f32> = (0..a.len()).map(|g| mean(alpha, g)).collect();
        let mut held: Vec<bool> = a.iter().map(|v| *v > 0.3).collect();
        let start = (0..a.len()).filter(|g| held[*g]).collect();
        flood(start, &mut held, |g| after[g] > 0.25, gw, gh);
        // the soft rim of what is held stays too
        let rim: Vec<f32> = held.iter().map(|h| *h as u8 as f32).collect();
        let (mut tmp, mut wide) = (vec![0.0f32; a.len()], vec![0.0f32; a.len()]);
        max_filter(&rim, gw, gh, 2, &mut tmp, &mut wide);
        for g in 0..a.len() {
            if wide[g] < 0.5 && after[g] > a[g] {
                self.cell(g)
                    .for_each(|i| alpha[i] = alpha[i].min(before[i]));
            }
        }
    }

    fn plan(&mut self, now: &[Rgb], was: &[Rgb], a: &[f32], gw: usize, gh: usize) -> Option<Plan> {
        let n = gw * gh;
        let (mut tmp, mut buf) = (vec![0.0f32; n], vec![0.0f32; n]);
        let open: Vec<f32> = a.iter().map(|v| (*v < 0.3) as u8 as f32).collect();
        max_filter(&open, gw, gh, 6, &mut tmp, &mut buf);
        let mut near = vec![0.0f32; n];
        box_blur_plane(&buf, gw, gh, 2, &mut tmp, &mut near);
        // cells with a person in reach; anywhere else the matte is empty and so is the work
        let body: Vec<f32> = a.iter().map(|v| (*v > 0.3) as u8 as f32).collect();
        box_blur_plane(&body, gw, gh, FAR, &mut tmp, &mut buf);
        let usable: Vec<f32> = (0..n)
            .map(|g| {
                if self.seen[g] < 3 || buf[g] < 1e-4 {
                    0.0
                } else {
                    near[g] * step(0.0, FADE, KEEP - self.age[g])
                }
            })
            .collect();
        if usable.iter().all(|u| *u < 0.02) {
            return None;
        }
        // the colour of the person: from cells that are solid, and that do not look like the room
        let hollow: Vec<f32> = a.iter().map(|v| 1.0 - v).collect();
        max_filter(&hollow, gw, gh, 1, &mut tmp, &mut buf);
        let solid: Vec<f32> = (0..n)
            .map(|g| {
                (a[g] > 0.9
                    && buf[g] < 0.2
                    && (self.seen[g] < 3 || apart(&now[g], &was[g]) > SAME_ROOM))
                    as u8 as f32
            })
            .collect();
        let mut spread = |v: &[f32], r: usize| {
            let mut out = vec![0.0f32; n];
            box_blur_plane(v, gw, gh, r, &mut tmp, &mut out);
            out
        };
        let (close, wide, far) = (spread(&solid, 5), spread(&solid, 11), spread(&solid, FAR));
        let mut person: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0f32; n]);
        for (c, person) in person.iter_mut().enumerate() {
            let v: Vec<f32> = now.iter().zip(&solid).map(|(p, s)| p[c] * s).collect();
            let (vc, vw, vf) = (spread(&v, 5), spread(&v, 11), spread(&v, FAR));
            for g in 0..n {
                person[g] = (vc[g] + 0.05 * vw[g] + 0.005 * vf[g])
                    / (close[g] + 0.05 * wide[g] + 0.005 * far[g] + 1e-6);
            }
        }
        let busy = (0..n)
            .map(|g| usable[g] > 0.02 && (a[g] > 0.004 || apart(&now[g], &was[g]) > 7.0))
            .collect();
        // a person who is nearly black cannot be told from a shadow: nothing is added to them
        let colourful = (0..n)
            .map(|g| step(25.0, 50.0, (0..3).map(|c| person[c][g]).fold(0.0, f32::max)))
            .collect();
        // the colours of the person, from what has been in front of the camera for a while
        self.colours.iter_mut().for_each(|c| *c *= 0.97);
        for g in 0..n {
            if solid[g] > 0.0 && (self.seen[g] < 3 || self.age[g] > MOMENT.1) {
                self.colours[colour_bin(&now[g])] += 1.0;
            }
        }
        let total: f32 = self.colours.iter().sum();
        let mut share = vec![None; self.colours.len()];
        let foreign = was
            .iter()
            .map(|c| {
                if total < 500.0 {
                    return 0.0; // not enough of the person seen yet
                }
                let bin = colour_bin(c);
                let near = share[bin].get_or_insert_with(|| around_bin(&self.colours, bin) / total);
                1.0 - step(0.002, 0.01, *near)
            })
            .collect();
        let moment = self
            .age
            .iter()
            .map(|age| 1.0 - step(MOMENT.0, MOMENT.1, *age))
            .collect();
        Some(Plan {
            moment,
            foreign,
            busy,
            usable,
            person,
            known: far.iter().map(|v| step(0.001, 0.008, *v)).collect(),
            colourful,
        })
    }

    fn fix(&self, rgba: &[u8], alpha: &mut [f32], fgr: &mut [u8], edge: &Edge, plan: &Plan) {
        let (w, h) = self.size;
        let (gw, gh) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let per = TILE / CELL;
        let mut tiles = Vec::new();
        for ty in 0..h.div_ceil(TILE) {
            for tx in 0..w.div_ceil(TILE) {
                // one cell more on each side: the grid is read bilinearly
                let ys = (ty * per).saturating_sub(1)..((ty + 1) * per + 1).min(gh);
                let used = ys.into_iter().any(|y| {
                    let xs = (tx * per).saturating_sub(1)..((tx + 1) * per + 1).min(gw);
                    plan.busy[y * gw + xs.start..y * gw + xs.end]
                        .iter()
                        .any(|u| *u)
                });
                if used {
                    tiles.push((tx * TILE, ty * TILE));
                }
            }
        }
        let next = Mutex::new(tiles.into_iter());
        let (curve, source) = (Curve::new(edge), &*alpha);
        let done: Vec<TileResult> = std::thread::scope(|sc| {
            let workers: Vec<_> = (0..WORKERS)
                .map(|_| {
                    sc.spawn(|| {
                        let mut out = Vec::new();
                        loop {
                            let tile = next.lock().unwrap_or_else(|p| p.into_inner()).next();
                            let Some((x, y)) = tile else { break };
                            out.push(self.tile(rgba, source, edge, &curve, plan, x, y));
                        }
                        out
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|t| t.join().unwrap_or_default())
                .collect()
        });
        for (i, a, colour, mix) in done.into_iter().flatten() {
            alpha[i] = a;
            for c in 0..3 {
                let f = fgr[i * 4 + c] as f32;
                fgr[i * 4 + c] = (f + (colour[c] - f) * mix + 0.5) as u8;
            }
        }
    }

    #[allow(clippy::too_many_arguments)] // one call, and every argument is another picture
    fn tile(
        &self,
        rgba: &[u8],
        alpha: &[f32],
        edge: &Edge,
        curve: &Curve,
        plan: &Plan,
        x0: usize,
        y0: usize,
    ) -> TileResult {
        let (w, h) = self.size;
        let grid = (w.div_ceil(CELL), h.div_ceil(CELL));
        let seen = |x: usize, y: usize| self.seen[(y / CELL) * grid.0 + x / CELL] >= 3;
        // the same radii as `refine_alpha`
        let grow = (edge.dilate > 0) as usize * (edge.dilate as usize / 2).max(1);
        let soft = (edge.blur > 0) as usize * (edge.blur as usize / 2).max(1);
        let pad = grow + soft;
        let (px, py) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
        let (qx, qy) = ((x0 + TILE + pad).min(w), (y0 + TILE + pad).min(h));
        let area = (px, py, qx, qy);

        // --- what needs a neighbourhood, at half size ---
        let half = (w.div_ceil(2), h.div_ceil(2));
        let reach = 2 + (AROUND + 2 * PATCH).max(2 * TEXTURE);
        let (hx, hy) = (
            (px / 2).saturating_sub(reach),
            (py / 2).saturating_sub(reach),
        );
        let (kx, ky) = (
            (qx.div_ceil(2) + reach).min(half.0),
            (qy.div_ceil(2) + reach).min(half.1),
        );
        let (hw, hh) = (kx - hx, ky - hy);
        let n = hw * hh;
        let small = |v: &[f32]| enlarge(|x, y| v[y * grid.0 + x], grid, CELL / 2, (hx, hy, kx, ky));
        let (usable, known) = (small(&plan.usable), small(&plan.known));
        let (moment, foreign) = (small(&plan.moment), small(&plan.foreign));
        let colourful = small(&plan.colourful);
        let person: [Vec<f32>; 3] = std::array::from_fn(|c| small(&plan.person[c]));
        // the way from room to person (squared), the picture along it, the picture itself (squared)
        let (mut way, mut along, mut all) = (vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]);
        let mut delta: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0f32; n]);
        let mut own = vec![0.0f32; n]; // the network's alpha after the edge curve
                                       // brightness of the room and of the picture
        let (mut room_luma, mut luma) = (vec![0.0f32; n], vec![0.0f32; n]);
        for k in 0..n {
            let (x, y) = ((hx + k % hw) * 2, (hy + k / hw) * 2);
            let (x2, y2) = ((x + 1).min(w - 1), (y + 1).min(h - 1));
            let four = [y * w + x, y * w + x2, y2 * w + x, y2 * w + x2];
            own[k] = curve.apply(four.iter().map(|i| alpha[*i]).sum::<f32>() * 0.25);
            if usable[k] < 0.02 || !seen(x, y) {
                continue;
            }
            for c in 0..3 {
                let mean =
                    |v: &dyn Fn(usize) -> f32| four.iter().map(|i| v(*i)).sum::<f32>() * 0.25;
                let was = mean(&|i| self.picture[i][c]);
                let d = mean(&|i| rgba[i * 4 + c] as f32) - was;
                let line = person[c][k] - was;
                delta[c][k] = d;
                way[k] += line * line;
                along[k] += line * d;
                all[k] += d * d;
                room_luma[k] += was / 3.0;
                luma[k] += (was + d) / 3.0;
            }
        }
        let (mut tmp, mut buf) = (vec![0.0f32; n], vec![0.0f32; n]);
        let mut same = vec![0.0f32; n];
        for d in &delta {
            box_blur_plane(d, hw, hh, 1, &mut tmp, &mut buf);
            for (s, v) in same.iter_mut().zip(&buf) {
                *s = s.max(v.abs());
            }
        }
        // The mix of the neighbourhood. A thin dark line of the wall has nearly the brightness of skin and says little by
        // itself: it takes the mix from the wall on both sides, or it would stay as a sharp line across the finger.
        let mut around = |v: &[f32], r: usize| {
            let mut out = vec![0.0f32; n];
            box_blur_plane(v, hw, hh, r, &mut tmp, &mut out);
            out
        };
        let (way_n, along_n, all_n) = (
            around(&way, AROUND),
            around(&along, AROUND),
            around(&all, AROUND),
        );
        // How much of the room's texture shows in the picture. Colour alone does not prove that a pixel is room: a white
        // cap in front of a white wall has the same. The person may be taken away only where the texture shows, or where the
        // person has nothing of that colour.
        let (room_mean, mean) = (around(&room_luma, TEXTURE), around(&luma, TEXTURE));
        let mut own_texture = vec![0.0f32; n];
        for k in 0..n {
            room_luma[k] -= room_mean[k];
            luma[k] -= mean[k];
            own_texture[k] = luma[k] * luma[k];
            luma[k] *= room_luma[k];
            room_luma[k] *= room_luma[k];
        }
        let (strength, shown, total) = (
            around(&room_luma, TEXTURE),
            around(&luma, TEXTURE),
            around(&own_texture, TEXTURE),
        );
        let keep: Vec<f32> = (0..n)
            .map(|k| {
                let (p, s) = (strength[k], shown[k].max(0.0));
                // the same pattern, not only something dark in the same place (correlation, squared)
                let alike = step(0.1, 0.35, s * s / (p * total[k] + 1.0));
                let texture = step(15.0, 60.0, p) * alike * (1.25 * s / (p + 1.0)).min(1.0);
                1.0 - moment[k] * texture.max(foreign[k])
            })
            .collect();
        let (mut near_mix, mut sure, mut cut) = (vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]);
        let mut more = vec![0.0f32; n];
        for k in 0..n {
            if way[k] == 0.0 && all[k] == 0.0 {
                continue; // not remembered
            }
            let t_n = (along_n[k] / (way_n[k] + 1.0)).clamp(0.0, 1.0);
            let t = ((along[k] + WEAK * t_n) / (way[k] + WEAK)).clamp(0.0, 1.0);
            let off = (all_n[k] - 2.0 * t_n * along_n[k] + t_n * t_n * way_n[k])
                .max(0.0)
                .sqrt();
            near_mix[k] = t_n;
            // sure when person and room differ clearly, and the picture lies between the two
            sure[k] = step(35.0, 70.0, way_n[k].sqrt())
                * known[k]
                * usable[k]
                * (1.0 - step(30.0, 60.0, off));
            cut[k] = (1.0 - step(9.0, 20.0, same[k])) * usable[k];
            more[k] = (stretch(t) - own[k]).max(0.0) * colourful[k];
        }
        // what is added must be a patch, not a speck or a line: opened with a square
        let negative: Vec<f32> = more.iter().map(|v| 1.0 - v).collect();
        max_filter(&negative, hw, hh, PATCH, &mut tmp, &mut buf);
        let eroded: Vec<f32> = buf.iter().map(|v| 1.0 - v).collect();
        max_filter(&eroded, hw, hh, PATCH, &mut tmp, &mut buf);

        // --- the pixels ---
        let full = |v: &[f32]| enlarge(|x, y| v[(y - hy) * hw + x - hx], half, 2, area);
        let (near_mix, sure, cut, patch) = (full(&near_mix), full(&sure), full(&cut), full(&buf));
        let keep = full(&keep);
        let person: [Vec<f32>; 3] = std::array::from_fn(|c| {
            enlarge(|x, y| plan.person[c][y * grid.0 + x], grid, CELL, area)
        });
        let (tw, th) = (qx - px, qy - py);
        let n = tw * th;
        let (mut target, mut mixes) = (vec![0.0f32; n], vec![0.0f32; n]);
        for k in 0..n {
            let (x, y) = (px + k % tw, py + k / tw);
            let i = y * w + x;
            let own = curve.apply(alpha[i]);
            target[k] = own;
            // the memory of this very pixel must exist, not only that of its neighbours
            if sure[k].max(cut[k]) < 0.01 || !seen(x, y) {
                continue;
            }
            let (mut way, mut along) = (WEAK, WEAK * near_mix[k]);
            for c in 0..3 {
                let was = self.picture[i][c];
                let line = person[c][k] - was;
                way += line * line;
                along += line * (rgba[i * 4 + c] as f32 - was);
            }
            let t = stretch((along / way).clamp(0.0, 1.0)).min(own + patch[k]);
            let wanted = (own * (1.0 - sure[k]) + t * sure[k]) * (1.0 - cut[k]);
            target[k] = wanted.max(own.min(keep[k]));
            mixes[k] = sure[k].max(cut[k]);
        }
        // what the refinement will make of it: the colour has to fit the alpha it is mixed with
        let (mut tmp, mut buf) = (vec![0.0f32; n], vec![0.0f32; n]);
        let mut last = target.clone();
        if grow > 0 {
            max_filter(&target, tw, th, grow, &mut tmp, &mut last);
        }
        if soft > 0 {
            box_blur_plane(&last, tw, th, soft, &mut tmp, &mut buf);
            last.copy_from_slice(&buf);
        }
        let mut out = Vec::new();
        for y in y0..(y0 + TILE).min(h) {
            for x in x0..(x0 + TILE).min(w) {
                let (k, i) = ((y - py) * tw + x - px, y * w + x);
                let mix = mixes[k];
                // nobody here before and after: the colour does not count either
                if mix < 0.01 || (last[k] <= 0.0 && alpha[i] <= 0.0) {
                    continue;
                }
                let f = last[k];
                let colour: Rgb = std::array::from_fn(|c| {
                    ((rgba[i * 4 + c] as f32 - (1.0 - f) * self.picture[i][c]) / f.max(0.004))
                        .clamp(0.0, 255.0)
                });
                out.push((i, curve.invert(target[k]), colour, mix));
            }
        }
        out
    }

    fn learn(&mut self, rgba: &[u8], now: &[Rgb], was: &[Rgb], sure: &[bool], shift: Rgb, dt: f32) {
        let (w, _) = self.size;
        let gw = w.div_ceil(CELL);
        let rate: Vec<f32> = (0..sure.len())
            .map(|g| {
                let fits = apart(&now[g], &was[g]) < SAME_ROOM;
                match (sure[g], self.seen[g]) {
                    (true, 0) => 1.0,
                    (true, 1..=2) => 0.5,
                    (true, _) if self.age[g] > STALE => 1.0,
                    (true, _) if fits => LEARN,
                    _ => 0.0,
                }
            })
            .collect();
        let rows = CELL * sure.len().div_ceil(gw).div_ceil(4);
        std::thread::scope(|sc| {
            for (band, chunk) in self.picture.chunks_mut(rows * w).enumerate() {
                let rate = &rate;
                sc.spawn(move || {
                    for (r, row) in chunk.chunks_mut(w).enumerate() {
                        let y = band * rows + r;
                        let cells = &rate[(y / CELL) * gw..];
                        for (x, p) in row.iter_mut().enumerate() {
                            let (r, i) = (cells[x / CELL], (y * w + x) * 4);
                            for c in 0..3 {
                                p[c] = if r > 0.0 {
                                    p[c] + (rgba[i + c] as f32 - p[c]) * r
                                } else {
                                    p[c] + shift[c]
                                };
                            }
                        }
                    }
                });
            }
        });
        for (g, r) in rate.iter().enumerate() {
            if *r > 0.0 {
                self.seen[g] = self.seen[g].saturating_add(1);
                self.age[g] = 0.0;
            } else {
                self.age[g] += dt;
            }
        }
    }
}

/// How fast the memory follows a room that changes slowly, per picture.
const LEARN: f32 = 0.15;

/// (pixel, alpha before the edge curve, colour, how much of the colour counts)
type TileResult = Vec<(usize, f32, Rgb, f32)>;

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 320;
    const H: usize = 200;
    const EDGE: Edge = Edge {
        dilate: 3,
        blur: 1,
        strength: 14.0,
        midpoint: 0.45,
    };

    /// A wall with dark grooves, and a skin-coloured bar `[x0, x1)` over it with the share `a`.
    fn scene(x0: usize, x1: usize, a: f32) -> (Vec<u8>, Vec<f32>) {
        let (mut rgba, mut alpha) = (vec![255u8; W * H * 4], vec![0.0f32; W * H]);
        for y in 0..H {
            for x in 0..W {
                let wall: Rgb = if x % 24 < 3 {
                    [120.0, 130.0, 130.0]
                } else {
                    [200.0, 210.0, 208.0]
                };
                let share = if (x0..x1).contains(&x) { a } else { 0.0 };
                for c in 0..3 {
                    let skin = [190.0, 110.0, 95.0][c];
                    rgba[(y * W + x) * 4 + c] = (skin * share + wall[c] * (1.0 - share)) as u8;
                }
                alpha[y * W + x] = share;
            }
        }
        (rgba, alpha)
    }

    fn learned() -> Room {
        let mut room = Room::default();
        let (empty, none) = scene(0, 0, 0.0);
        for _ in 0..5 {
            let mut fgr = empty.clone();
            room.clean(&empty, &mut none.clone(), &mut fgr, (W, H), &EDGE, 0.033);
        }
        room
    }

    fn clean(room: &mut Room, rgba: &[u8], alpha: &[f32]) -> (Vec<f32>, Vec<u8>) {
        let (mut a, mut f) = (alpha.to_vec(), rgba.to_vec());
        room.clean(rgba, &mut a, &mut f, (W, H), &EDGE, 0.033);
        (a, f)
    }

    #[test]
    fn wall_kept_beside_a_finger_is_cut_away() {
        let mut room = learned();
        let (rgba, truth) = scene(120, 160, 1.0);
        let mut wrong = truth.clone();
        for y in 0..H {
            wrong[y * W + 160..y * W + 172].fill(1.0); // 12 pixels of wall taken for the person
        }
        let (a, _) = clean(&mut room, &rgba, &wrong);
        assert!(a[100 * W + 168] < 0.1, "{}", a[100 * W + 168]);
        assert!(a[100 * W + 140] > 0.95, "{}", a[100 * W + 140]);
    }

    #[test]
    fn a_smeared_finger_the_network_lost_comes_back_without_the_wall() {
        let mut room = learned();
        // a solid hand, and beside it a half transparent smear that the network does not see
        let (hand, a_hand) = scene(100, 150, 1.0);
        let (smear, _) = scene(150, 175, 0.5);
        let mut rgba = hand;
        for y in 0..H {
            let r = (y * W + 150) * 4..(y * W + 175) * 4;
            rgba[r.clone()].copy_from_slice(&smear[r]);
        }
        let (a, fgr) = clean(&mut room, &rgba, &a_hand);
        let i = 100 * W + 162;
        let share = Curve::new(&EDGE).apply(a[i]);
        assert!((share - 0.5).abs() < 0.12, "alpha after the curve {share}");
        // the colour is the skin again, not skin mixed with the wall
        assert!(fgr[i * 4 + 1].abs_diff(110) < 25, "{}", fgr[i * 4 + 1]);
    }

    #[test]
    fn a_jump_of_the_exposure_does_not_turn_the_room_into_a_person() {
        let mut room = learned();
        let (mut rgba, alpha) = scene(100, 200, 1.0);
        for px in rgba.as_chunks_mut::<4>().0 {
            for v in &mut px[..3] {
                *v = (*v as f32 * 0.9) as u8; // less than what restarts the memory
            }
        }
        let (a, _) = clean(&mut room, &rgba, &alpha);
        let added = (0..W * H)
            .filter(|i| alpha[*i] == 0.0 && a[*i] > 0.1)
            .count();
        assert_eq!(added, 0);
    }

    #[test]
    fn a_loose_piece_goes_only_when_it_looks_like_the_room() {
        let (rgba, mut alpha) = scene(100, 200, 1.0);
        for y in 80..100 {
            alpha[y * W + 260..y * W + 280].fill(0.8); // held on to by the network
        }
        let (a, _) = clean(&mut learned(), &rgba, &alpha);
        assert_eq!(a[90 * W + 270], 0.0);
        assert!(a[90 * W + 150] > 0.95);
        // a hand whose arm is out of the picture stays
        let mut hand = rgba.clone();
        for y in 80..100 {
            for x in 260..280 {
                hand[(y * W + x) * 4..][..3].copy_from_slice(&[190, 110, 95]);
            }
        }
        let (a, _) = clean(&mut learned(), &hand, &alpha);
        assert!(a[90 * W + 270] > 0.7, "{}", a[90 * W + 270]);
    }

    #[test]
    fn nothing_changes_where_the_room_was_never_seen_or_was_seen_long_ago() {
        let (rgba, alpha) = scene(120, 160, 1.0);
        assert_eq!(clean(&mut Room::default(), &rgba, &alpha).0, alpha);
        let mut room = learned();
        room.age.fill(KEEP + 1.0);
        assert_eq!(clean(&mut room, &rgba, &alpha).0, alpha);
    }

    #[test]
    fn a_white_cap_in_front_of_a_white_wall_has_no_holes_once_it_is_there() {
        let mut room = learned();
        let (mut rgba, alpha) = scene(100, 200, 1.0);
        for y in 0..H {
            for x in 100..200 {
                rgba[(y * W + x) * 4..][..3].copy_from_slice(&[200, 210, 208]); // the colour of the wall
            }
        }
        // While it is new, a band at its outline can still be taken for wall: the grooves beside it are in reach.
        let mut last = alpha.clone();
        for i in 0..25 {
            last = clean(&mut room, &rgba, &alpha).0;
            assert!(last[100 * W + 150] > 0.9, "the middle, picture {i}");
        }
        let lowest = (100..200).map(|x| last[100 * W + x]).fold(1.0, f32::min);
        assert!(lowest > 0.95, "after 0.8 s: {lowest}");
    }

    #[test]
    fn a_plain_wall_beside_the_hand_goes_when_the_person_has_nothing_of_its_colour() {
        let plain = |x1: usize| {
            let (mut rgba, alpha) = scene(100, x1, 1.0);
            for y in 0..H {
                for x in (0..100).chain(x1..W) {
                    rgba[(y * W + x) * 4..][..3].copy_from_slice(&[200, 210, 208]);
                }
            }
            (rgba, alpha)
        };
        let mut room = Room::default();
        let (wall, _) = plain(100);
        for _ in 0..5 {
            clean(&mut room, &wall, &vec![0.0; W * H]);
        }
        let (rgba, alpha) = plain(200);
        for _ in 0..25 {
            clean(&mut room, &rgba, &alpha);
        }
        let mut wrong = alpha.clone();
        for y in 0..H {
            wrong[y * W + 200..y * W + 216].fill(1.0); // wall taken for the person
        }
        let (a, _) = clean(&mut room, &rgba, &wrong);
        let left = Curve::new(&EDGE).apply(a[100 * W + 210]);
        assert!(left < 0.1, "wall left on screen: {left}");
        assert!(a[100 * W + 150] > 0.95, "{}", a[100 * W + 150]);
    }

    #[test]
    fn a_moved_camera_starts_a_new_memory() {
        let mut room = learned();
        let (rgba, alpha) = (vec![30u8; W * H * 4], vec![0.0f32; W * H]);
        clean(&mut room, &rgba, &alpha);
        assert!(room.seen.iter().all(|s| *s <= 1));
        assert!((room.picture[0][0] - 30.0).abs() < 1.0);
    }

    #[test]
    fn the_curve_and_its_inverse_cancel_out() {
        let c = Curve::new(&EDGE);
        for i in 0..=20 {
            let a = i as f32 / 20.0;
            assert!((c.apply(c.invert(a)) - a).abs() < 0.01, "{a}");
        }
    }

    // a timing: only meaningful in a release build
    #[cfg(not(debug_assertions))]
    #[test]
    fn cleaning_is_cheap_enough_for_every_frame_at_720p() {
        let (w, h) = (1280usize, 720usize);
        let wall = vec![200u8; w * h * 4];
        let mut room = Room::default();
        for _ in 0..4 {
            room.clean(
                &wall,
                &mut vec![0.0; w * h],
                &mut wall.clone(),
                (w, h),
                &EDGE,
                0.03,
            );
        }
        // a person in the middle and an arm to each side
        let (mut rgba, mut alpha) = (wall.clone(), vec![0.0f32; w * h]);
        for y in 0..h {
            for x in 0..w {
                if (x > 400 && x < 880 && y > 200) || (y > 380 && y < 480 && x > 100 && x < 1180) {
                    alpha[y * w + x] = 1.0;
                    rgba[(y * w + x) * 4 + 1] = 90;
                }
            }
        }
        let mut fgr = rgba.clone();
        let t = std::time::Instant::now();
        for _ in 0..10 {
            room.clean(&rgba, &mut alpha.clone(), &mut fgr, (w, h), &EDGE, 0.03);
        }
        let ms = t.elapsed().as_secs_f64() * 100.0;
        println!("room memory at 1280x720: {ms:.1} ms");
        assert!(ms < 40.0, "too slow for every frame: {ms:.1} ms");
    }
}
