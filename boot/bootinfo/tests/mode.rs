//! The loader's choice of a graphics mode (docs/12 section 8.3) and the
//! option `mode=`.

use stillkey_bootinfo::mode::{MODE_MAX_BYTES, Offered, asked, choose};
use stillkey_bootinfo::{FB_FORMAT_BGRX, FB_FORMAT_NONE, FB_FORMAT_RGBX};

fn mode(width: u32, height: u32) -> Offered {
    Offered {
        width,
        height,
        stride_pixels: width,
        format: FB_FORMAT_BGRX,
    }
}

/// Some of what this VM's firmware offers, in its order: the mode it starts
/// in first.
fn vm() -> Vec<Offered> {
    let sizes = [
        (1280, 800),
        (640, 480),
        (800, 480),
        (800, 600),
        (832, 624),
        (960, 640),
        (1024, 600),
        (1024, 768),
        (1152, 864),
        (1920, 1080),
        (2560, 1600),
    ];
    sizes.map(|(width, height)| mode(width, height)).to_vec()
}

#[test]
fn without_the_option_the_mode_of_the_design_is_taken() {
    assert_eq!(choose(vm(), Some(0), None), Some(0));
    assert_eq!(choose(vm(), None, None), Some(0));
    // Wherever it is in the list, and whatever mode the firmware is in.
    let mut moved = vm();
    moved.swap(0, 7);
    assert_eq!(choose(moved.clone(), Some(0), None), Some(7));
    assert_eq!(choose(moved, Some(10), None), Some(7));
}

#[test]
fn the_size_the_option_names_is_taken_when_it_is_offered() {
    assert_eq!(choose(vm(), Some(0), Some((1024, 768))), Some(7));
    assert_eq!(choose(vm(), Some(0), Some((800, 600))), Some(3));
    assert_eq!(choose(vm(), Some(0), Some((1280, 800))), Some(0));
    // A size that is not offered: as without the option.
    assert_eq!(choose(vm(), Some(0), Some((1000, 700))), Some(0));
    assert_eq!(choose(vm(), Some(0), Some((768, 1024))), Some(0));
}

#[test]
fn without_the_mode_of_the_design_the_one_with_the_most_pixels_is_taken() {
    let list = [mode(640, 480), mode(1920, 1080), mode(1024, 768)];
    assert_eq!(choose(list, Some(0), None), Some(1));
    assert_eq!(choose(list, Some(0), Some((1280, 800))), Some(1));
    // Two with as many pixels: the one the firmware is in, and else the
    // first.
    let list = [mode(800, 600), mode(600, 800), mode(640, 480)];
    assert_eq!(choose(list, Some(1), None), Some(1));
    assert_eq!(choose(list, Some(2), None), Some(0));
    assert_eq!(choose(list, None, None), Some(0));
}

#[test]
fn a_mode_with_a_framebuffer_larger_than_a_program_can_map_is_never_taken() {
    assert_eq!(MODE_MAX_BYTES, 64 << 20);
    // 4096 rows of 4096 pixels are 64 MiB; one row more is too much.
    let (fits, over) = (mode(4096, 4096), mode(4096, 4097));
    assert_eq!(choose([mode(640, 480), over, fits], Some(0), None), Some(2));
    assert_eq!(choose([mode(640, 480), over], Some(0), None), Some(0));
    // The scan line counts, not the width.
    let padded = Offered {
        stride_pixels: 8192,
        ..mode(4096, 2160)
    };
    assert_eq!(choose([mode(640, 480), padded], Some(0), None), Some(0));
    // Not when the option names it, and not as the mode of the design.
    assert_eq!(
        choose([mode(640, 480), over], Some(0), Some((4096, 4097))),
        Some(0)
    );
    let wide = Offered {
        stride_pixels: 1 << 20,
        ..mode(1280, 800)
    };
    assert_eq!(choose([mode(640, 480), wide], Some(0), None), Some(0));
    assert_eq!(choose([wide, mode(640, 480)], Some(0), None), Some(1));
    // A size whose bytes no number holds.
    let huge = Offered {
        stride_pixels: u32::MAX,
        ..mode(u32::MAX, u32::MAX)
    };
    assert_eq!(choose([mode(640, 480), huge], Some(1), None), Some(0));
}

#[test]
fn only_a_mode_of_32_bits_that_makes_sense_is_taken() {
    let other = |width, height| Offered {
        format: FB_FORMAT_NONE,
        ..mode(width, height)
    };
    assert_eq!(
        choose([other(1280, 800), mode(640, 480)], Some(0), None),
        Some(1)
    );
    assert_eq!(
        choose(
            [other(1024, 768), mode(640, 480)],
            Some(0),
            Some((1024, 768))
        ),
        Some(1)
    );
    assert_eq!(
        choose([other(1280, 800), other(640, 480)], Some(0), None),
        None
    );
    assert_eq!(choose(Vec::new(), None, None), None);
    assert_eq!(choose(Vec::new(), Some(0), Some((1024, 768))), None);
    // A format number that is none of the three.
    let odd = Offered {
        format: 7,
        ..mode(1280, 800)
    };
    assert_eq!(choose([odd, mode(640, 480)], Some(0), None), Some(1));
    // A scan line shorter than the width, and a mode without pixels.
    let short = Offered {
        stride_pixels: 1279,
        ..mode(1280, 800)
    };
    assert_eq!(
        choose(
            [short, mode(0, 800), mode(1280, 0), mode(640, 480)],
            Some(0),
            None
        ),
        Some(3)
    );
    // Red first is as good as blue first.
    let red = Offered {
        format: FB_FORMAT_RGBX,
        ..mode(1280, 800)
    };
    assert_eq!(choose([mode(640, 480), red], Some(0), None), Some(1));
}

#[test]
fn of_two_modes_of_one_size_the_current_one_is_taken_and_else_the_first() {
    let red = Offered {
        format: FB_FORMAT_RGBX,
        ..mode(1280, 800)
    };
    let list = [mode(640, 480), red, mode(1280, 800)];
    assert_eq!(choose(list, Some(2), None), Some(2));
    assert_eq!(choose(list, Some(1), None), Some(1));
    assert_eq!(choose(list, Some(0), None), Some(1));
    // The same for the size the option names.
    let padded = Offered {
        stride_pixels: 1088,
        ..mode(1024, 768)
    };
    let list = [mode(1280, 800), mode(1024, 768), padded];
    assert_eq!(choose(list, Some(2), Some((1024, 768))), Some(2));
    assert_eq!(choose(list, Some(0), Some((1024, 768))), Some(1));
    // A current mode that is not in the list.
    assert_eq!(choose(list, Some(9), None), Some(0));
}

#[test]
fn the_option_names_a_size_in_decimal_and_the_first_such_word_counts() {
    assert_eq!(asked(b"mode=1024x768"), Some((1024, 768)));
    assert_eq!(asked(b"test=m4-mode mode=1024x768"), Some((1024, 768)));
    assert_eq!(asked(b"mode=800x600 qemu_exit=on"), Some((800, 600)));
    assert_eq!(asked(b"mode=800x600 mode=1024x768"), Some((800, 600)));
    assert_eq!(asked(b"mode=01024x0768"), Some((1024, 768)));
    // A word ends at a space.
    assert_eq!(asked(b"mode=1024x7 68"), Some((1024, 7)));
    assert_eq!(asked(b"mode=4294967295x1"), Some((u32::MAX, 1)));
    let odd = [
        "",
        "test=m4-mode",
        "mode=",
        "mode=1024",
        "mode=1024x",
        "mode=x768",
        "mode=x",
        "mode=1024X768",
        "mode=1024x768x32",
        "mode=+1024x768",
        "mode=1024x-768",
        "mode=0x768",
        "mode=1024x0",
        "mode=4294967296x768",
        "mode=1024x99999999999999999999",
        "xmode=1024x768",
        "mode =1024x768",
        "MODE=1024x768",
        "mode=1024 x768",
        "mode=bad mode=1024x768",
        "mode=1024x768,",
        "test=mode=1024x768",
    ];
    for cmdline in odd {
        assert_eq!(asked(cmdline.as_bytes()), None, "{cmdline}");
    }
}
