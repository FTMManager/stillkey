//! Step 6: the graphics mode. It is the one the firmware is in, unless the
//! rule of docs/12 section 8.3 chooses another that the firmware offers.
//! Nothing is drawn.

use stillkey_bootinfo::mode::{self, Offered};
use stillkey_bootinfo::{
    FB_FORMAT_BGRX, FB_FORMAT_NONE, FB_FORMAT_RGBX, FRAMEBUFFER_VIRT, Framebuffer,
};
use uefi::boot::{self, OpenProtocolAttributes, OpenProtocolParams};
use uefi::proto::console::gop::{GraphicsOutput, ModeInfo, PixelFormat};

use crate::log;

/// The format of a mode with a linear framebuffer of 32 bits.
fn format_of(format: PixelFormat) -> Option<u32> {
    match format {
        PixelFormat::Rgb => Some(FB_FORMAT_RGBX),
        PixelFormat::Bgr => Some(FB_FORMAT_BGRX),
        // A bit-mask format or no linear framebuffer at all.
        _ => None,
    }
}

/// What the choice needs to know of a mode. A number too large for the
/// record makes it a mode that is never chosen.
fn offered(info: &ModeInfo) -> Offered {
    let number = |value: usize| u32::try_from(value).unwrap_or(0);
    let (width, height) = info.resolution();
    Offered {
        width: number(width),
        height: number(height),
        stride_pixels: number(info.stride()),
        format: format_of(info.pixel_format()).unwrap_or(FB_FORMAT_NONE),
    }
}

/// Changes the mode when the rule chooses one the firmware is not in, and
/// says so in one line. A mode the firmware refuses costs one line too, and
/// the boot goes on in the mode the firmware is in then.
fn select(gop: &mut GraphicsOutput, cmdline: &[u8]) {
    // The mode the firmware is in is found by what the choice looks at. The
    // whole record holds a bit mask as well, which firmware need not fill in
    // for a mode of the two byte orders.
    let now = offered(&gop.current_mode_info());
    let current = gop.modes().position(|mode| offered(mode.info()) == now);
    let list = gop.modes().map(|mode| offered(mode.info()));
    let Some(place) = mode::choose(list, current, mode::asked(cmdline)) else {
        return;
    };
    if current == Some(place) {
        return;
    }
    let Some(chosen) = gop.modes().nth(place) else {
        return;
    };
    let (width, height) = chosen.info().resolution();
    match gop.set_mode(&chosen) {
        Ok(()) => log!("SK:LOADER:GOP_SET mode={}x{}", width, height),
        Err(error) => log!(
            "SK:LOADER:GOP_REFUSED mode={}x{} status={:#x}",
            width,
            height,
            error.status().0
        ),
    }
}

/// The mode the boot goes on in, if it has a linear 32-bit framebuffer that
/// makes sense. `cmdline` may name a size (`mode=`).
pub fn capture(cmdline: &[u8]) -> Option<Framebuffer> {
    let handle = boot::get_handle_for_protocol::<GraphicsOutput>().ok()?;
    // SAFETY: `GetProtocol` leaves the protocol with the firmware driver that
    // owns it. The loader reads the modes and the framebuffer address, may
    // set one of the modes the driver itself offers, and closes the protocol
    // when this returns. Nothing else runs meanwhile: boot services have one
    // thread, and the loader starts no other image.
    let mut gop = unsafe {
        boot::open_protocol::<GraphicsOutput>(
            OpenProtocolParams {
                handle,
                agent: boot::image_handle(),
                controller: None,
            },
            OpenProtocolAttributes::GetProtocol,
        )
    }
    .ok()?;
    let gop = gop.get_mut()?;
    select(gop, cmdline);

    let mode = gop.current_mode_info();
    // Without a linear framebuffer of 32 bits: serial only.
    let format = format_of(mode.pixel_format())?;
    let (width, height) = mode.resolution();
    let stride = mode.stride();
    let mut buffer = gop.frame_buffer();
    let record = Framebuffer {
        phys_base: buffer.as_mut_ptr() as u64,
        size: buffer.size() as u64,
        virt_base: FRAMEBUFFER_VIRT,
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        stride_pixels: u32::try_from(stride).ok()?,
        format,
    };
    // The rule the kernel applies before it writes a pixel (docs/02 section
    // 6). A mode that fails it is not handed over: serial only.
    record.is_well_formed().then_some(record)
}
