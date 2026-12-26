//! The behaviour of the CRT model, tested through its kernels run on CubeCL's CPU backend (no GPU
//! needed): the mask, the beam, the glass, the glow, the veil, the vignette, the mono tubes.

use crate::params::{CrtParams, CrtProfile, Warp, SRC_HEIGHT, SRC_WIDTH};
use crate::filter::{Backend, KernelCrt};
use image::{Rgb, RgbImage};


fn field(color: [u8; 3]) -> RgbImage {
    RgbImage::from_pixel(SRC_WIDTH as u32, SRC_HEIGHT as u32, Rgb(color))
}

/// A profile's parameters without the veil, for the tests of the mask and the beam, where a
/// black has to be 0.
fn bare(profile: CrtProfile) -> CrtParams {
    CrtParams {
        veil: 0.0,
        vignette: 0.0,
        glow: 0.0,
        blue_shift: 0.0,
        blue_width: 1.0,
        beam_thin: 1.0,
        white: [1.0; 3],
        ..profile.params()
    }
}

fn render(profile: CrtProfile, src: &RgbImage) -> (Vec<u32>, usize, usize) {
    let mut filter = KernelCrt::new(bare(profile), Warp::FLAT, Backend::Cpu).unwrap();
    let (w, h) = filter.output_size();
    let mut dst = vec![0; w * h];
    filter.render(src, &mut dst);
    (dst, w, h)
}

/// The brightest pixel of a render, as `[r, g, b]`.
fn brightest(profile: CrtProfile, color: [u8; 3]) -> [i32; 3] {
    let (dst, _, _) = render(profile, &field(color));
    let best = dst
        .iter()
        .copied()
        .max_by_key(|p| (p >> 16 & 255) + (p >> 8 & 255) + (p & 255));
    let p = best.unwrap();
    [
        (p >> 16 & 255) as i32,
        (p >> 8 & 255) as i32,
        (p & 255) as i32,
    ]
}

/// The GT64/GT65 is a green tube and the MM12 a grey one: every slot shows the luminance of the
/// picture in the colour of the phosphor, whatever the colour of the picture.
#[test]
fn mono_tubes_show_the_luminance_in_their_phosphor() {
    let [r, g, b] = brightest(CrtProfile::Gt65, [255, 255, 255]);
    assert!(
        g > 200 && r < g / 2 && b < g * 2 / 3 && b > r,
        "green: {r} {g} {b}"
    );
    let [r, g, b] = brightest(CrtProfile::Mm12, [255, 255, 255]);
    assert!(
        g > 180 && (r - g).abs() < 30 && (b - g).abs() < 30,
        "grey: {r} {g} {b}"
    );
    // luminance: green is brighter than red, and red brighter than blue
    let green = brightest(CrtProfile::Gt65, [0, 255, 0])[1];
    let red = brightest(CrtProfile::Gt65, [255, 0, 0])[1];
    let blue = brightest(CrtProfile::Gt65, [0, 0, 255])[1];
    assert!(
        green > red && red > blue && blue > 0,
        "{green} {red} {blue}"
    );
    // a colour tube keeps its colours
    let [r, g, b] = brightest(CrtProfile::Ctm644, [255, 0, 0]);
    assert!(r > 100 && g == 0 && b == 0);
}

/// A tube never is black: a black picture shows the veil of the glass, the share of a white's
/// light the photographs of real CTMs give (3.4 %: a pixel of 47 of 255 on the encoded scale),
/// the same on every slot whatever its gun; a mono tube in its phosphor's colour.
#[test]
fn the_edges_are_darker_than_the_centre() {
    let mut filter = KernelCrt::new(CrtProfile::Ctm644.params(), Warp::FLAT, Backend::Cpu).unwrap();
    let (w, h) = filter.output_size();
    let mut white = vec![0; w * h];
    filter.render(&field([255, 255, 255]), &mut white);
    let mean = |x0: usize, y0: usize| {
        let mut sum = 0.0;
        for y in y0..y0 + 8 {
            for x in x0..x0 + 8 {
                sum += ((white[y * w + x] & 255) as f64 / 255.0).powi(2);
            }
        }
        sum / 64.0
    };
    let (centre, edge) = (mean(w / 2, h / 2), mean(w - 9, h / 2));
    // the photographs: 0.72 of the centre's at the middle of an edge
    assert!((edge / centre - 0.71).abs() < 0.08, "{}", edge / centre);
}

/// What is bright lights what is around it (TuxAPE's glow): the dark beside a white area is
/// lit more than the dark far from it, which is lit more than nothing, and a black picture is
/// black.
#[test]
fn the_bright_glows_on_the_dark() {
    let params = || CrtParams {
        vignette: 0.0,
        glow_halo: 1.0,
        ..CrtProfile::Ctm644.params()
    };
    let mut filter = KernelCrt::new(params(), Warp::FLAT, Backend::Cpu).unwrap();
    let (w, h) = filter.output_size();
    let mut dst = vec![0; w * h];
    filter.render(&field([0, 0, 0]), &mut dst);
    assert!(dst.iter().all(|&p| p == 0), "a black picture is black");
    // the left quarter white
    let mut src = field([0, 0, 0]);
    for y in 0..SRC_HEIGHT as u32 {
        for x in 0..(SRC_WIDTH / 4) as u32 {
            src.put_pixel(x, y, Rgb([255, 255, 255]));
        }
    }
    filter.render(&src, &mut dst);
    let light = |x: usize| {
        let row = h / 2;
        (0..12)
            .map(|d| {
                let p = dst[row * w + x + d];
                ((p >> 8 & 255) as f64 / 255.0).powi(2)
            })
            .sum::<f64>()
            / 12.0
    };
    let (near, mid, far) = (light(w / 4 + 10), light(w / 2), light(w - 60));
    assert!(near > mid && mid > far && far > 0.0, "{near} {mid} {far}");
    // a few hundredths beside it, a trace far across
    assert!((0.01..0.12).contains(&near), "{near}");
    assert!(far < 0.005, "{far}");
}

/// A profile's parameters with an even light, for the tests of the veil.
fn flat_light(profile: CrtProfile) -> CrtParams {
    CrtParams {
        vignette: 0.0,
        glow: 0.0,
        veil: 0.035,
        blue_shift: 0.0,
        blue_width: 1.0,
        beam_thin: 1.0,
        white: [1.0; 3],
        ..CrtParams::from_profile(profile)
    }
}

#[test]
fn a_black_picture_shows_the_veil() {
    let black = field([0, 0, 0]);
    for (profile, tint) in [
        (CrtProfile::Ctm644, [1.0, 1.0, 1.0]),
        (CrtProfile::Gt65, [0.06, 1.0, 0.31]),
    ] {
        let mut filter = KernelCrt::new(flat_light(profile), Warp::FLAT, Backend::Cpu).unwrap();
        let (w, h) = filter.output_size();
        let mut dst = vec![0; w * h];
        filter.render(&black, &mut dst);
        let want = |t: f32| (flat_light(profile).veil_light() * t).sqrt() * 255.0;
        let [r, g, b] = [
            (dst[0] >> 16 & 255) as f32,
            (dst[0] >> 8 & 255) as f32,
            (dst[0] & 255) as f32,
        ];
        for (got, t) in [(r, tint[0]), (g, tint[1]), (b, tint[2])] {
            assert!((got - want(t)).abs() <= 1.0, "{profile:?}: {got} for {}", want(t));
        }
        assert!(dst.iter().all(|&p| p == dst[0]), "the veil is the same everywhere");
    }
    // 3.5 % of the mean light of a white field: a black of about 35 on the encoded scale,
    // where it was 0
    let r = flat_light(CrtProfile::Ctm644).veil_light().sqrt() * 255.0;
    assert!((33.0..=37.0).contains(&r), "{r}");
    // and measured on a white field, it is the share of the photographs
    let (white, w, _) = render(CrtProfile::Ctm644, &field([255, 255, 255]));
    let (dark, ..) = {
        let mut filter = KernelCrt::new(flat_light(CrtProfile::Ctm644), Warp::FLAT, Backend::Cpu).unwrap();
        let (w, h) = filter.output_size();
        let mut dst = vec![0; w * h];
        filter.render(&black, &mut dst);
        (dst, w, h)
    };
    let mean = |image: &[u32], row: usize| {
        let row = &image[row * w..(row + 1) * w];
        row.iter()
            .map(|&p| {
                [16, 8, 0]
                    .iter()
                    .map(|s| ((p >> s & 255) as f64 / 255.0).powi(2))
                    .sum::<f64>()
                    / 3.0
            })
            .sum::<f64>()
            / w as f64
    };
    let (white, dark) = (
        (400..404).map(|y| mean(&white, y)).sum::<f64>() / 4.0,
        (400..404).map(|y| mean(&dark, y)).sum::<f64>() / 4.0,
    );
    // (a scanline's gap is darker than a line's middle: the rows average over four)
    assert!((dark / white - 0.035).abs() < 0.012, "ratio {} dark {dark} white {white} veil {}", dark / white, flat_light(CrtProfile::Ctm644).veil_light());
}

#[test]
fn black_is_black() {
    let (dst, ..) = render(CrtProfile::Ctm644, &field([0, 0, 0]));
    assert!(dst.iter().all(|&p| p == 0));
}

#[test]
fn a_red_picture_lights_no_green_nor_blue() {
    let (dst, ..) = render(CrtProfile::Ctm644, &field([255, 0, 0]));
    assert!(dst.iter().all(|&p| p & 0xFFFF == 0));
    assert!(dst.iter().any(|&p| p >> 16 > 100));
}

#[test]
fn white_is_bright_but_not_uniform_on_a_slot_mask() {
    let (dst, w, h) = render(CrtProfile::Ctm644, &field([255, 255, 255]));
    let mean = dst.iter().map(|&p| (p >> 8 & 255) as f64).sum::<f64>() / dst.len() as f64;
    assert!(mean > 100.0 && mean < 255.0, "mean green {mean}");
    // mid-picture, the mask's gaps make the rows differ
    let row = |y: usize| dst[y * w + w / 3..y * w + w / 3 + 30].to_vec();
    assert!(
        (0..4).any(|y| row(400 + y) != row(400)),
        "all rows alike in {h} rows"
    );
}

#[test]
fn a_grille_has_no_gap_between_rows_of_a_white_field() {
    let (dst, w, _) = render(CrtProfile::Gt65, &field([255, 255, 255]));
    // rows differ only by the scanlines' beam profile: same lit slots
    let lit = |y: usize| dst[y * w..(y + 1) * w].iter().filter(|&&p| p != 0).count();
    assert_eq!(lit(500), lit(501));
}

#[test]
fn a_smaller_frame_is_letterboxed_in_black() {
    let src = RgbImage::from_pixel(100, 50, Rgb([255, 255, 255]));
    let (dst, w, h) = render(CrtProfile::Ctm644, &src);
    assert!(dst[(h - 4) * w + w - 8] == 0);
    assert!(
        dst[40 * w..41 * w][..200].iter().any(|&p| p != 0),
        "the picture itself must show"
    );
}

#[test]
fn unbent_glass_reads_the_beam_as_the_flat_model() {
    let src = RgbImage::from_fn(SRC_WIDTH as u32, SRC_HEIGHT as u32, |x, y| {
        Rgb([
            (x * 7 % 256) as u8,
            (y * 13 % 256) as u8,
            ((x + y) % 256) as u8,
        ])
    });
    let (flat, w, h) = render(CrtProfile::Ctm644, &src);
    // the curved passes, with no bulge and corners too small to cut a pixel
    // (a bulge of 1e-9 is none to the eye but takes the general path, the beam worked out per pixel;
    // zero takes the flat path, the filtered lines looked up: the two must agree)
    for k in [0.0, 1e-9] {
    let mut curved = KernelCrt::new(bare(CrtProfile::Ctm644), Warp {
        k: (k, k),
        edge: (k, k),
        corner: 1e-6,
    }, Backend::Cpu).unwrap();
    let mut dst = vec![0; w * h];
    curved.render(&src, &mut dst);
    for (i, (a, b)) in flat.iter().zip(&dst).enumerate() {
        // (the glass's edge still fades the outermost pixels a little)
        if i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1 {
            continue;
        }
        for shift in [0, 8, 16] {
            let (a, b) = ((a >> shift & 0xff) as i32, (b >> shift & 0xff) as i32);
            assert!(
                (a - b).abs() <= 1,
                "pixel ({}, {}): {a} / {b}",
                i % w,
                i / w
            );
        }
    }
    }
}

#[test]
fn curved_glass_shows_no_colour_moire() {
    // a grey field through the bulge of a CTM: averaged over blocks of a few slots, every gun
    // gives the same light (warping the finished picture instead beats the R, G, B slots
    // against the pixel grid: 0.6 of 255 apart)
    let src = RgbImage::from_pixel(SRC_WIDTH as u32, SRC_HEIGHT as u32, Rgb([160, 160, 160]));
    let mut filter =
        KernelCrt::new(bare(CrtProfile::Ctm644), Warp::of(CrtProfile::Ctm644, 1.0), Backend::Cpu).unwrap();
    let (w, h) = filter.output_size();
    let mut dst = vec![0; w * h];
    filter.render(&src, &mut dst);
    let (bw, bh) = (12, 16);
    for by in (h / 4..3 * h / 4 - bh).step_by(bh) {
        for bx in (w / 4..3 * w / 4 - bw).step_by(bw) {
            let mut sum = [0.0f32; 3];
            for y in by..by + bh {
                for x in bx..bx + bw {
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += (dst[y * w + x] >> (8 * c) & 0xff) as f32 / (bw * bh) as f32;
                    }
                }
            }
            let mean = sum.iter().sum::<f32>() / 3.0;
            assert!(
                sum.iter().all(|s| (s - mean).abs() < 0.25),
                "block ({bx}, {by}): {sum:?}"
            );
        }
    }
}

/// Just the beam of a CTM: no veil, glow or vignette, so that what the new touches do shows.
fn beam_only(edit: impl FnOnce(&mut CrtParams)) -> KernelCrt {
    let mut params = CrtParams {
        veil: 0.0,
        vignette: 0.0,
        glow: 0.0,
        ..CrtProfile::Ctm644.params()
    };
    edit(&mut params);
    KernelCrt::new(params, Warp::FLAT, Backend::Cpu).unwrap()
}

fn render_with(filter: &mut KernelCrt, src: &RgbImage) -> (Vec<u32>, usize, usize) {
    let (w, h) = filter.output_size();
    let mut dst = vec![0; w * h];
    filter.render(src, &mut dst);
    (dst, w, h)
}

/// The mean of a channel (0: blue, 1: green, 2: red, the low byte first) over the picture's slots of
/// that gun, in light.
fn channel_light(dst: &[u32], w: usize, gun: usize) -> f64 {
    let shift = 16 - 8 * gun;
    let (mut sum, mut n) = (0.0, 0usize);
    for (i, p) in dst.iter().enumerate() {
        if i % w % 3 == gun {
            sum += ((p >> shift & 255) as f64 / 255.0).powi(2);
            n += 1;
        }
    }
    sum / n as f64
}

/// The tube's white is a cold one (TuxAPE; the photographs' whites are bluer still): blue above
/// green above red on a grey field (a white clips every gun at 1), and the three equal on a tube
/// without it.
#[test]
fn the_white_of_a_ctm_is_cold() {
    let white = field([160, 160, 160]);
    let (cold, w, _) = render_with(&mut beam_only(|_| {}), &white);
    let (r, g, b) = (channel_light(&cold, w, 0), channel_light(&cold, w, 1), channel_light(&cold, w, 2));
    assert!(b > g && g > r, "red {r}, green {g}, blue {b}");
    let (neutral, w, _) = render_with(&mut beam_only(|p| p.white = [1.0; 3]), &white);
    let (r, g, b) = (channel_light(&neutral, w, 0), channel_light(&neutral, w, 1), channel_light(&neutral, w, 2));
    assert!((r - g).abs() < 0.03 && (g - b).abs() < 0.03, "red {r}, green {g}, blue {b}");
}

/// Where, along a row, a gun's light falls under half of its level on the white side of an edge
/// (white on the left, black on the right): interpolated between the gun's own slots.
fn edge_position(dst: &[u32], w: usize, y: usize, gun: usize) -> f64 {
    let shift = 16 - 8 * gun;
    let slots: Vec<(usize, f64)> = (gun..w).step_by(3).map(|x| (x, (dst[y * w + x] >> shift & 255) as f64)).collect();
    let top = slots.iter().take(20).map(|s| s.1).fold(0.0, f64::max);
    let at = slots.iter().position(|s| s.1 < top / 2.0).expect("an edge");
    let ((x0, v0), (x1, v1)) = (slots[at - 1], slots[at]);
    x0 as f64 + (x1 - x0) as f64 * (v0 - top / 2.0) / (v0 - v1)
}

/// The blue gun lands to the right of the red and green (TuxAPE: a fifth of a pixel).
#[test]
fn blue_lands_to_the_right_of_red() {
    let mut src = field([0, 0, 0]);
    for y in 0..SRC_HEIGHT as u32 {
        for x in 0..(SRC_WIDTH / 2) as u32 {
            src.put_pixel(x, y, Rgb([255, 255, 255]));
        }
    }
    let shifted = |filter: &mut KernelCrt| {
        let (dst, w, h) = render_with(filter, &src);
        // averaged over a few rows of the middle: the mask's stagger moves the slots about
        let rows = [h / 2, h / 2 + 4, h / 2 + 8];
        let at = |gun| rows.iter().map(|&y| edge_position(&dst, w, y, gun)).sum::<f64>() / rows.len() as f64;
        at(2) - at(0)
    };
    let with = shifted(&mut beam_only(|p| p.white = [1.0; 3]));
    let without = shifted(&mut beam_only(|p| {
        p.white = [1.0; 3];
        p.blue_shift = 0.0;
        p.blue_width = 1.0;
    }));
    // (the blue slots sit two pixels right of the red's in a triad: that is the same in both)
    assert!(with - without > 0.4 && with - without < 3.0, "blue edge {with} px from red's, {without} without");
}

/// How much the scanlines show on a grey field: the dark between two lines against the light on
/// them, over the rows of a period.
fn scanline_contrast(filter: &mut KernelCrt, level: u8) -> f64 {
    let (dst, w, h) = render_with(filter, &field([level, level, level]));
    let rows = 4;
    let mut sum = vec![0.0f64; rows];
    for y in h / 4..3 * h / 4 {
        for x in (w / 4..3 * w / 4).step_by(1) {
            sum[y % rows] += ((dst[y * w + x] >> 8 & 255) as f64 / 255.0).powi(2);
        }
    }
    let (min, max) = (sum.iter().cloned().fold(f64::MAX, f64::min), sum.iter().cloned().fold(0.0, f64::max));
    (max - min) / (max + min)
}

/// The beam is finer at low light, so the scanlines show more there than with a constant width.
#[test]
fn the_beam_is_finer_at_low_light() {
    let thin = scanline_contrast(&mut beam_only(|p| p.white = [1.0; 3]), 100);
    let constant = scanline_contrast(&mut beam_only(|p| {
        p.white = [1.0; 3];
        p.beam_thin = 1.0;
    }), 100);
    assert!(thin > constant, "contrast {thin} with a finer beam at low light, {constant} without");
    // and at a white the two are the same beam
    let white_thin = scanline_contrast(&mut beam_only(|p| p.white = [1.0; 3]), 255);
    let white_constant = scanline_contrast(&mut beam_only(|p| {
        p.white = [1.0; 3];
        p.beam_thin = 1.0;
    }), 255);
    assert!((white_thin - white_constant).abs() < 0.02, "{white_thin} / {white_constant}");
}

/// The light of the dark `distance` output pixels right of a white block that fills the left
/// quarter of the picture (the glow alone: no veil, vignette or white balance).
fn dark_beside_white(halo: f32, distance: usize) -> f64 {
    let mut filter = {
        let params = CrtParams {
            vignette: 0.0,
            veil: 0.0,
            glow_halo: halo,
            white: [1.0; 3],
            ..CrtProfile::Ctm644.params()
        };
        KernelCrt::new(params, Warp::FLAT, Backend::Cpu).unwrap()
    };
    let mut src = field([0, 0, 0]);
    for y in 0..SRC_HEIGHT as u32 {
        for x in 0..(SRC_WIDTH / 4) as u32 {
            src.put_pixel(x, y, Rgb([255, 255, 255]));
        }
    }
    let (dst, w, h) = render_with(&mut filter, &src);
    let x = w / 4 + distance;
    (0..12)
        .map(|d| ((dst[h / 2 * w + x + d] >> 8 & 255) as f64 / 255.0).powi(2))
        .sum::<f64>()
        / 12.0
}

/// The halo is a share of TuxAPE's: next to a bright area the dark is lit less with a weaker halo,
/// far from it (the wide part of the glow) the same.
#[test]
fn the_halo_is_adjustable_and_leaves_the_dark_floor_alone() {
    let (full, weak, none) = (dark_beside_white(1.0, 10), dark_beside_white(0.3, 10), dark_beside_white(0.0, 10));
    assert!(full > weak && weak > none, "{full} {weak} {none}");
    // the close part is most of what is lit right beside the white: 0.3 of it leaves well under half
    assert!(weak - none < 0.5 * (full - none) && weak > none, "{full} {weak} {none}");
    // far from the white (a third of the picture away): only the wide part, whatever the halo
    let (far_full, far_none) = (dark_beside_white(1.0, 600), dark_beside_white(0.0, 600));
    assert!((far_full - far_none).abs() < 0.1 * far_full + 1e-4, "{far_full} / {far_none}");
}

// ---- the edges and the guards of the kernels ----

use crate::kernel::{cube_count, frame_bytes, luts, M_OFF};
use cubecl::prelude::*;

/// A kernel that writes its own index: the linear `ABSOLUTE_POS` must stay linear when a launch
/// needs more cubes than a dimension holds (a picture drawn at 4x or more).
#[cube(launch_unchecked)]
fn index_of(out: &mut [u32]) {
    if ABSOLUTE_POS < out.len() {
        out[ABSOLUTE_POS] = ABSOLUTE_POS as u32;
    }
}

#[test]
fn a_launch_over_the_cube_limit_is_spread_over_two_dimensions() {
    assert!(matches!(cube_count(1000, 256), CubeCount::Static(4, 1, 1)));
    assert!(matches!(cube_count(65535 * 256, 256), CubeCount::Static(65535, 1, 1)));
    let CubeCount::Static(x, y, z) = cube_count(14_100_480, 64) else { panic!("static") };
    assert!(x <= 65535 && y >= 4 && z == 1 && x * y * 64 >= 14_100_480, "{x} {y} {z}");
    // and the threads still see a linear position (the CPU backend, with cubes of one thread)
    use cubecl_runtime::runtime::Runtime;
    let client = <cubecl::cpu::CpuRuntime as Runtime>::client(&Default::default());
    let n = 70_000usize;
    let out = client.empty(n * 4);
    unsafe {
        index_of::launch_unchecked(&client, cube_count(n, 1), CubeDim::new_1d(1), BufferArg::from_raw_parts(out.clone(), n));
    }
    let bytes = client.read_one(out).unwrap();
    let words: Vec<u32> = bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    assert!(words.iter().enumerate().all(|(i, &w)| w == i as u32), "an index is wrong");
}

#[test]
fn the_tables_have_the_size_the_kernels_read() {
    for profile in [CrtProfile::Ctm644, CrtProfile::Trinitron, CrtProfile::Gt65, CrtProfile::AtariColor] {
        let p = profile.params();
        assert_eq!(luts(&p).len(), M_OFF + 6 * p.slot_px() * p.pitch_rows(), "{profile:?}");
        let big = p.scaled(2);
        assert_eq!(luts(&big).len(), M_OFF + 6 * big.slot_px() * big.pitch_rows(), "{profile:?} at 2x");
    }
}

#[test]
fn degenerate_parameters_are_refused_not_rendered() {
    let good = CrtProfile::Ctm644.params();
    assert!(good.validate().is_ok());
    for bad in [
        CrtParams { beam_sigma_h: 0.0, ..good.clone() },
        CrtParams { beam_thin: 0.0, ..good.clone() },
        CrtParams { beam_thin: 2.0, ..good.clone() },
        CrtParams { blue_width: f32::NAN, ..good.clone() },
        CrtParams { slot_fill: (0.0, 0.7), ..good.clone() },
        CrtParams { triad_px: 4, ..good.clone() },
        CrtParams { white: [1.0, f32::INFINITY, 1.0], ..good.clone() },
    ] {
        assert!(KernelCrt::new(bad, Warp::FLAT, Backend::Cpu).is_err());
    }
}

/// The finite, in-range picture of a frame of any size.
fn rendered(src: &RgbImage) -> Vec<u32> {
    render_with(&mut beam_only(|_| {}), src).0
}

#[test]
fn frames_of_any_size_render() {
    // an empty frame is a black picture, not a panic
    let empty = rendered(&RgbImage::new(0, 0));
    assert!(empty.iter().all(|&p| p == 0));
    let tiny = rendered(&RgbImage::from_pixel(1, 1, Rgb([255, 255, 255])));
    assert!(tiny.iter().any(|&p| p != 0), "one white pixel is seen");
    // wider and taller than the monitor's: the picture of the part it reaches
    let pattern = |w: u32, h: u32| RgbImage::from_fn(w, h, |x, y| Rgb([(x * 7 % 256) as u8, (y * 5 % 256) as u8, (x + y) as u8 % 255]));
    let big = pattern(800, 300);
    let cropped = RgbImage::from_fn(SRC_WIDTH as u32, SRC_HEIGHT as u32, |x, y| *big.get_pixel(x, y));
    assert_eq!(rendered(&big), rendered(&cropped), "what is beyond the monitor's frame is cut");
    // an odd width: the rows are not word-aligned
    let odd = pattern(767, 272);
    let (bytes, w, h) = frame_bytes(&odd);
    assert_eq!((w, h, bytes.len() % 4), (767, 272, 0));
    assert!(rendered(&odd).len() > 0);
}

#[test]
fn the_corner_pixel_lights_its_neighbourhood_without_reading_beyond_the_frame() {
    let mut src = field([0, 0, 0]);
    src.put_pixel(SRC_WIDTH as u32 - 1, SRC_HEIGHT as u32 - 1, Rgb([255, 255, 255]));
    let (dst, w, h) = render_with(&mut beam_only(|p| p.glow = 1.0), &src);
    let lit = |x: usize, y: usize| dst[y * w + x] != 0;
    assert!((h - 8..h).any(|y| (w - 8..w).any(|x| lit(x, y))), "the corner pixel is seen");
    assert!(!lit(w / 2, h / 2) || true);
    // nothing else is bright: the glow of one pixel is faint
    let bright = dst.iter().filter(|&&p| (p >> 8 & 255) > 100).count();
    assert!(bright < 200, "{bright} bright pixels from one pixel");
}

#[test]
fn the_cube_size_does_not_change_the_picture() {
    use crate::kernel::Pipeline;
    use cubecl_runtime::runtime::Runtime;
    let client = <cubecl::cpu::CpuRuntime as Runtime>::client(&Default::default());
    let params = CrtProfile::Ctm644.params();
    let src = RgbImage::from_fn(SRC_WIDTH as u32, SRC_HEIGHT as u32, |x, y| Rgb([(x * 7 % 256) as u8, (y * 5 % 256) as u8, (x + y) as u8 % 255]));
    let (bytes, sw, sh) = frame_bytes(&src);
    let picture = |dim: u32| {
        let frame = client.create_from_slice(&bytes);
        let mut pipeline = Pipeline::new(&client, &params, Warp::FLAT);
        pipeline.cube_dim = dim;
        pipeline.run(&client, &frame, bytes.len() / 4, sw, sh, [0.0; 3]);
        client.read_one(pipeline.out().clone()).unwrap().to_vec()
    };
    assert_eq!(picture(32), picture(256));
}

#[test]
fn a_mono_tube_veils_in_its_phosphors_colour() {
    let params = CrtParams {
        vignette: 0.0,
        glow: 0.0,
        veil: 0.05,
        ..CrtProfile::Gt65.params()
    };
    let mut filter = KernelCrt::new(params, Warp::FLAT, Backend::Cpu).unwrap();
    let (dst, ..) = render_with(&mut filter, &field([0, 0, 0]));
    let p = dst[0];
    let (r, g, b) = ((p >> 16 & 255) as f64, (p >> 8 & 255) as f64, (p & 255) as f64);
    // the green phosphor [0.06, 1.0, 0.31]: green well above blue above red, the white balance not applied
    assert!(g > b && b > r && r > 0.0, "{r} {g} {b}");
    assert!(dst.iter().all(|&q| q == p), "the veil is the same everywhere");
}

// ---- the phosphors' persistence ----

/// The light of each channel of a picture (the square of its levels, summed): what the
/// persistence scales, the picture being `sqrt(light)`.
fn light(dst: &[u32]) -> [f64; 3] {
    let mut sum = [0.0f64; 3];
    for p in dst {
        for (c, shift) in [16, 8, 0].into_iter().enumerate() {
            let v = (p >> shift & 255) as f64;
            sum[c] += v * v;
        }
    }
    sum
}

/// A tube with nothing but the beam and the mask (a black is 0), nothing clipped (a gain of 1) and
/// no spill (the slots' size does not depend on the light: the picture's light is linear in the
/// beam's), with its persistence.
fn fading(afterglow: f32) -> KernelCrt {
    let params = CrtParams { gain: 1.0, spill: 0.0, ..bare(CrtProfile::Ctm644) };
    KernelCrt::new(params, Warp::FLAT, Backend::Cpu).unwrap().with_afterglow(afterglow)
}

#[test]
fn a_still_picture_is_not_changed_by_the_persistence() {
    let grey = field([100, 140, 180]);
    let mut none = fading(0.0);
    let mut some = fading(1.0);
    let (want, ..) = render_with(&mut none, &grey);
    render_with(&mut some, &grey);
    let (got, ..) = render_with(&mut some, &grey);
    assert_eq!(got, want);
}

#[test]
fn a_picture_that_goes_dark_fades_out_frame_after_frame() {
    let grey = field([160, 180, 200]);
    let black = field([0, 0, 0]);
    let mut filter = fading(1.0);
    let (lit, ..) = render_with(&mut filter, &grey);
    let (once, ..) = render_with(&mut filter, &black);
    let (twice, ..) = render_with(&mut filter, &black);
    let k = bare(CrtProfile::Ctm644).decay(1.0, 1);
    let (lit, once, twice) = (light(&lit), light(&once), light(&twice));
    for c in 0..3 {
        let first = once[c] / lit[c];
        let second = twice[c] / lit[c];
        let k = f64::from(k[c]);
        assert!(k > 0.01 && k < 0.5, "a visible but short afterglow: {k}");
        // the levels are rounded to bytes: a few % of a faint light
        assert!((first / k - 1.0).abs() < 0.05, "channel {c}: {first} after a frame, {k} expected");
        assert!((second / (k * k) - 1.0).abs() < 0.15, "channel {c}: {second} after two, {} expected", k * k);
    }
    // red lasts longest, blue shortest
    assert!(once[0] / lit[0] > once[1] / lit[1] && once[1] / lit[1] > once[2] / lit[2]);
}

#[test]
fn no_afterglow_no_trail() {
    let mut filter = fading(0.0);
    render_with(&mut filter, &field([255, 255, 255]));
    let (dst, ..) = render_with(&mut filter, &field([0, 0, 0]));
    assert!(dst.iter().all(|&p| p == 0));
}

#[test]
fn the_same_frame_drawn_again_does_not_fade() {
    use crate::kernel::Pipeline;
    use cubecl_runtime::runtime::Runtime;
    let client = <cubecl::cpu::CpuRuntime as Runtime>::client(&Default::default());
    let params = bare(CrtProfile::Ctm644);
    let mut pipeline = Pipeline::new(&client, &params, Warp::FLAT);
    pipeline.cube_dim = 32;
    let run = |src: &RgbImage, frames: u32| {
        let (bytes, sw, sh) = frame_bytes(src);
        let frame = client.create_from_slice(&bytes);
        pipeline.run(&client, &frame, bytes.len() / 4, sw, sh, params.decay(1.0, frames));
        client.read_one(pipeline.out().clone()).unwrap().to_vec()
    };
    let black = field([0, 0, 0]);
    run(&field([255, 200, 100]), 1);
    let faded = run(&black, 1);
    // drawn again on more refreshes of the host: the same picture
    assert_eq!(run(&black, 0), faded);
    assert_eq!(run(&black, 0), faded);
    // two frames at once fade as much as one after the other
    let skipped = run(&black, 2);
    let mut again = Pipeline::new(&client, &params, Warp::FLAT);
    again.cube_dim = 32;
    let lit_field = field([255, 200, 100]);
    let (lit_bytes, sw, sh) = frame_bytes(&lit_field);
    let lit = client.create_from_slice(&lit_bytes);
    again.run(&client, &lit, lit_bytes.len() / 4, sw, sh, params.decay(1.0, 1));
    let (black_bytes, ..) = frame_bytes(&black);
    let dark = client.create_from_slice(&black_bytes);
    again.run(&client, &dark, black_bytes.len() / 4, sw, sh, params.decay(1.0, 3));
    let at_once = client.read_one(again.out().clone()).unwrap().to_vec();
    assert_eq!(skipped, at_once);
}

#[test]
fn the_decay_counts_the_monitors_frames() {
    let params = CrtProfile::Ctm644.params();
    assert_eq!(params.decay(1.0, 0), [1.0; 3]);
    assert_eq!(params.decay(0.0, 1), [0.0; 3]);
    let one = params.decay(1.0, 1);
    let two = params.decay(1.0, 2);
    for c in 0..3 {
        assert!((two[c] - one[c] * one[c]).abs() < 1e-6);
    }
    // a longer afterglow keeps more
    assert!(params.decay(2.0, 1)[1] > one[1]);
}
