//! The keyboard controller (docs/03 section 5.6, docs/12 section 8.2): how
//! the kernel starts an 8042 whose state after the firmware it does not rely
//! on, and what its interrupt handler does with a byte. The ports are behind
//! a trait: the kernel gives the real ones, the tests a model.

/// Status bit 0: the controller has a byte for port `0x60`.
pub const STATUS_OUTPUT_FULL: u8 = 1 << 0;
/// Status bit 1: the controller has not yet taken the last byte written.
pub const STATUS_INPUT_FULL: u8 = 1 << 1;
/// Status bit 5: the byte in the output buffer is the auxiliary device's.
pub const STATUS_AUXILIARY: u8 = 1 << 5;

/// Configuration bit 0: the keyboard's bytes raise IRQ 1.
pub const CONFIG_KEYBOARD_IRQ: u8 = 1 << 0;
/// Configuration bit 1: the auxiliary device's bytes raise IRQ 12.
pub const CONFIG_AUXILIARY_IRQ: u8 = 1 << 1;
/// Configuration bit 4: the keyboard's clock is held, so it sends nothing.
pub const CONFIG_KEYBOARD_OFF: u8 = 1 << 4;
/// Configuration bit 5: the same for the auxiliary device.
pub const CONFIG_AUXILIARY_OFF: u8 = 1 << 5;
/// Configuration bit 6: scan-code set 2 is turned into set 1.
pub const CONFIG_TRANSLATION: u8 = 1 << 6;

pub const COMMAND_READ_CONFIG: u8 = 0x20;
pub const COMMAND_WRITE_CONFIG: u8 = 0x60;
pub const COMMAND_AUXILIARY_OFF: u8 = 0xA7;
pub const COMMAND_KEYBOARD_OFF: u8 = 0xAD;
pub const COMMAND_KEYBOARD_ON: u8 = 0xAE;

/// What the keyboard is told, in this order: stop scanning; use scan-code
/// set 2; scan again. It acknowledges each byte.
pub const KEYBOARD_BYTES: [u8; 4] = [0xF5, 0xF0, 0x02, 0xF4];
pub const ACKNOWLEDGE: u8 = 0xFA;

/// How often one wait looks at the status port. With the pause the kernel
/// makes between two looks, a tenth of a millisecond, one wait gives up
/// after a fifth of a second.
pub const TRIES: u32 = 2000;
/// The bytes one emptying of the output buffer reads at most. The buffer
/// holds one, and with both devices off nothing fills it again.
pub const DRAIN_MAX: u32 = 16;
/// The bytes that may come before an acknowledgement: a key that was on
/// its way when the keyboard was told to stop.
pub const STRAY_MAX: u32 = 16;

/// The controller's two ports, and time.
pub trait Ports {
    /// Reads port `0x64`.
    fn status(&mut self) -> u8;
    /// Reads port `0x60`.
    fn data(&mut self) -> u8;
    /// Writes port `0x64`.
    fn command(&mut self, byte: u8);
    /// Writes port `0x60`.
    fn send(&mut self, byte: u8);
    /// Lets a little time pass between two looks at the status port.
    fn pause(&mut self);
}

/// The configuration byte the kernel writes, from the one it read: IRQ 1
/// and translation on, IRQ 12 off, the keyboard's clock on, the auxiliary
/// device's off. The other bits stay.
pub const fn configured(config: u8) -> u8 {
    (config | CONFIG_KEYBOARD_IRQ | CONFIG_TRANSLATION | CONFIG_AUXILIARY_OFF)
        & !(CONFIG_AUXILIARY_IRQ | CONFIG_KEYBOARD_OFF)
}

/// Waits until the status port has every bit of `clear` clear and every bit
/// of `set` set. `false`: it did not in `TRIES` looks.
fn wait(ports: &mut impl Ports, clear: u8, set: u8) -> bool {
    for look in 0..TRIES {
        if look != 0 {
            ports.pause();
        }
        let status = ports.status();
        if status & clear == 0 && status & set == set {
            return true;
        }
    }
    false
}

/// Writes a command to the controller, when it can take one.
fn command(ports: &mut impl Ports, byte: u8) -> bool {
    let free = wait(ports, STATUS_INPUT_FULL, 0);
    if free {
        ports.command(byte);
    }
    free
}

/// Writes a byte to port `0x60`, when the controller can take one.
fn send(ports: &mut impl Ports, byte: u8) -> bool {
    let free = wait(ports, STATUS_INPUT_FULL, 0);
    if free {
        ports.send(byte);
    }
    free
}

/// The byte the controller answers with, if one comes.
fn answer(ports: &mut impl Ports) -> Option<u8> {
    wait(ports, 0, STATUS_OUTPUT_FULL).then(|| ports.data())
}

/// Reads port `0x60` until the output buffer is empty. `false`: it still
/// was not after `DRAIN_MAX` bytes.
fn drain(ports: &mut impl Ports) -> bool {
    for _ in 0..DRAIN_MAX {
        if ports.status() & STATUS_OUTPUT_FULL == 0 {
            return true;
        }
        ports.data();
    }
    false
}

/// Sends the keyboard one byte and reads until it acknowledges it.
fn tell(ports: &mut impl Ports, byte: u8) -> bool {
    if !send(ports, byte) {
        return false;
    }
    for _ in 0..=STRAY_MAX {
        match answer(ports) {
            Some(ACKNOWLEDGE) => return true,
            Some(_) => {}
            None => return false,
        }
    }
    false
}

/// The six steps of the start-up. `false`: a step got no answer, and the
/// machine is treated as having no keyboard; the caller leaves IRQ 1 masked.
pub fn start(ports: &mut impl Ports) -> bool {
    // 1: neither device sends while the controller is set up.
    if !command(ports, COMMAND_KEYBOARD_OFF) || !command(ports, COMMAND_AUXILIARY_OFF) {
        return false;
    }
    // 2: what was typed before now is nobody's.
    if !drain(ports) {
        return false;
    }
    // 3: the configuration byte.
    if !command(ports, COMMAND_READ_CONFIG) {
        return false;
    }
    let Some(config) = answer(ports) else {
        return false;
    };
    if !command(ports, COMMAND_WRITE_CONFIG) || !send(ports, configured(config)) {
        return false;
    }
    // 4: the keyboard's port.
    if !command(ports, COMMAND_KEYBOARD_ON) {
        return false;
    }
    // 5: the keyboard itself.
    if !KEYBOARD_BYTES.iter().all(|&byte| tell(ports, byte)) {
        return false;
    }
    // 6: the caller unmasks IRQ 1 over an empty buffer.
    drain(ports)
}

/// What the interrupt handler found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The controller had no byte: the handler read nothing.
    Nothing,
    /// A byte of the auxiliary device: read, so that the controller goes on,
    /// and thrown away, so that a mouse never types.
    Dropped,
    /// A byte of the keyboard.
    Key(u8),
}

/// The handler's one look at the controller.
pub fn take(ports: &mut impl Ports) -> Taken {
    let status = ports.status();
    if status & STATUS_OUTPUT_FULL == 0 {
        return Taken::Nothing;
    }
    let byte = ports.data();
    if status & STATUS_AUXILIARY != 0 { Taken::Dropped } else { Taken::Key(byte) }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Wrote {
        Command(u8),
        Data(u8),
    }
    use Wrote::{Command, Data};

    /// A model of the controller and its keyboard.
    struct Model {
        /// Nothing answers: every read gives `0xFF`.
        dead: bool,
        config: u8,
        /// What waits for port `0x60`, and whether it is the auxiliary
        /// device's.
        output: VecDeque<(u8, bool)>,
        /// The next write to port `0x60` is the configuration byte.
        config_follows: bool,
        /// The controller answers the command that reads the configuration.
        gives_config: bool,
        /// The keyboard acknowledges its first so many bytes.
        acknowledges: usize,
        /// Bytes the keyboard sends before each acknowledgement.
        strays: usize,
        /// Looks at the status port an answer stays away for.
        late: u32,
        waiting: u32,
        /// The output buffer is full whatever is read.
        stuck_full: bool,
        /// The input buffer never empties.
        stuck_busy: bool,
        /// The input buffer never empties once this command was written.
        busy_from: Option<u8>,
        keyboard_bytes: usize,
        wrote: Vec<Wrote>,
        status_reads: u32,
        data_reads: u32,
        pauses: u32,
    }

    impl Model {
        fn new(config: u8) -> Model {
            Model {
                dead: false,
                config,
                output: VecDeque::new(),
                config_follows: false,
                gives_config: true,
                acknowledges: usize::MAX,
                strays: 0,
                late: 0,
                waiting: 0,
                stuck_full: false,
                stuck_busy: false,
                busy_from: None,
                keyboard_bytes: 0,
                wrote: Vec::new(),
                status_reads: 0,
                data_reads: 0,
                pauses: 0,
            }
        }

        fn answer(&mut self, byte: u8) {
            self.output.push_back((byte, false));
            self.waiting = self.late;
        }
    }

    impl Ports for Model {
        fn status(&mut self) -> u8 {
            self.status_reads += 1;
            if self.dead {
                return 0xFF;
            }
            let mut status = 0;
            if self.stuck_busy {
                status |= STATUS_INPUT_FULL;
            }
            if self.waiting > 0 {
                self.waiting -= 1;
            } else if let Some(&(_, auxiliary)) = self.output.front() {
                status |= STATUS_OUTPUT_FULL;
                if auxiliary {
                    status |= STATUS_AUXILIARY;
                }
            }
            if self.stuck_full {
                status |= STATUS_OUTPUT_FULL;
            }
            status
        }

        fn data(&mut self) -> u8 {
            self.data_reads += 1;
            if self.dead {
                return 0xFF;
            }
            self.output.pop_front().map_or(0, |(byte, _)| byte)
        }

        fn command(&mut self, byte: u8) {
            self.wrote.push(Command(byte));
            if self.busy_from == Some(byte) {
                self.stuck_busy = true;
            }
            match byte {
                COMMAND_READ_CONFIG if self.gives_config => self.answer(self.config),
                COMMAND_WRITE_CONFIG => self.config_follows = true,
                _ => {}
            }
        }

        fn send(&mut self, byte: u8) {
            self.wrote.push(Data(byte));
            if self.config_follows {
                self.config_follows = false;
                self.config = byte;
                return;
            }
            self.keyboard_bytes += 1;
            if self.keyboard_bytes <= self.acknowledges {
                for stray in 0..self.strays {
                    self.answer(0x1E + stray as u8);
                }
                self.answer(ACKNOWLEDGE);
            }
        }

        fn pause(&mut self) {
            self.pauses += 1;
        }
    }

    /// What a start-up that goes well writes, for the configuration it read.
    fn whole(config: u8) -> Vec<Wrote> {
        let mut wrote = vec![
            Command(COMMAND_KEYBOARD_OFF),
            Command(COMMAND_AUXILIARY_OFF),
            Command(COMMAND_READ_CONFIG),
            Command(COMMAND_WRITE_CONFIG),
            Data(configured(config)),
            Command(COMMAND_KEYBOARD_ON),
        ];
        wrote.extend(KEYBOARD_BYTES.map(Data));
        wrote
    }

    #[test]
    fn the_configuration_gets_irq_1_and_translation_and_loses_irq_12() {
        assert_eq!(configured(0x00), 0x61);
        assert_eq!(configured(0xFF), 0xED);
        // What QEMU's controller has at power-on, and what firmware that ran
        // its keyboard driver leaves.
        assert_eq!(configured(0x04), 0x65);
        assert_eq!(configured(0x47), 0x65);
        // A keyboard that was off is on; a mouse that was on is off.
        assert_eq!(configured(0x13) & (CONFIG_KEYBOARD_OFF | CONFIG_AUXILIARY_IRQ), 0);
        assert_eq!(configured(0x13) & CONFIG_AUXILIARY_OFF, CONFIG_AUXILIARY_OFF);
        // Bits 2, 3 and 7 are not the kernel's.
        for config in 0..=255u8 {
            assert_eq!(configured(config) & 0x8C, config & 0x8C);
        }
    }

    #[test]
    fn a_controller_that_answers_is_started_in_the_order_of_the_design() {
        for config in [0x00, 0x04, 0x13, 0x47, 0x65, 0xFF] {
            let mut model = Model::new(config);
            assert!(start(&mut model), "configuration {config:#x}");
            assert_eq!(model.wrote, whole(config), "configuration {config:#x}");
            assert_eq!(model.config, configured(config));
            assert!(model.output.is_empty(), "a byte is left in the output buffer");
            // Nothing had to be waited for.
            assert_eq!(model.pauses, 0);
        }
    }

    #[test]
    fn a_bus_with_nothing_on_it_is_given_up_after_one_wait_and_never_written() {
        let mut model = Model::new(0);
        model.dead = true;
        assert!(!start(&mut model));
        assert_eq!(model.wrote, []);
        assert_eq!((model.status_reads, model.data_reads), (TRIES, 0));
        assert!(model.pauses <= TRIES);
    }

    #[test]
    fn a_controller_that_never_takes_a_byte_is_given_up() {
        let mut model = Model::new(0);
        model.stuck_busy = true;
        assert!(!start(&mut model));
        assert_eq!(model.wrote, []);
        assert_eq!(model.status_reads, TRIES);
    }

    #[test]
    fn a_controller_that_takes_no_byte_for_the_keyboard_ends_the_start_there() {
        let mut model = Model::new(0);
        model.busy_from = Some(COMMAND_KEYBOARD_ON);
        assert!(!start(&mut model));
        // The keyboard's port was opened, and the keyboard was told nothing.
        assert_eq!(model.wrote, whole(0)[..6]);
    }

    #[test]
    fn bytes_that_waited_before_the_start_are_thrown_away() {
        let mut model = Model::new(0x47);
        model.output.extend([(0x1C, false), (0x09, true), (0x9C, false)]);
        assert!(start(&mut model));
        assert_eq!(model.wrote, whole(0x47));
        assert!(model.output.is_empty());
    }

    #[test]
    fn an_output_buffer_that_never_empties_is_given_up() {
        let mut model = Model::new(0);
        model.stuck_full = true;
        assert!(!start(&mut model));
        // Both devices were turned off; nothing after that.
        assert_eq!(model.wrote, [Command(COMMAND_KEYBOARD_OFF), Command(COMMAND_AUXILIARY_OFF)]);
        assert_eq!(model.data_reads, DRAIN_MAX);
    }

    #[test]
    fn a_controller_that_keeps_its_configuration_to_itself_is_given_up() {
        let mut model = Model::new(0x47);
        model.gives_config = false;
        assert!(!start(&mut model));
        assert_eq!(model.wrote, whole(0x47)[..3]);
        assert_eq!(model.config, 0x47);
    }

    #[test]
    fn a_keyboard_that_does_not_acknowledge_a_byte_ends_the_start_there() {
        for acknowledged in 0..KEYBOARD_BYTES.len() {
            let mut model = Model::new(0x47);
            model.acknowledges = acknowledged;
            assert!(!start(&mut model), "{acknowledged} bytes acknowledged");
            // The byte that got no answer is the last thing written.
            assert_eq!(model.wrote, whole(0x47)[..6 + acknowledged + 1]);
        }
    }

    #[test]
    fn a_byte_that_is_not_an_acknowledgement_is_passed_over() {
        let mut model = Model::new(0x47);
        model.strays = 3;
        assert!(start(&mut model));
        assert_eq!(model.wrote, whole(0x47));
        assert!(model.output.is_empty());
    }

    #[test]
    fn a_keyboard_that_only_sends_other_bytes_is_given_up() {
        let mut model = Model::new(0x47);
        model.strays = STRAY_MAX as usize + 1;
        assert!(!start(&mut model));
        assert_eq!(model.wrote, whole(0x47)[..7]);
    }

    #[test]
    fn an_answer_is_waited_for_with_a_pause_before_each_new_look() {
        let mut model = Model::new(0x47);
        model.late = TRIES - 1;
        assert!(start(&mut model));
        assert_eq!(model.wrote, whole(0x47));
        // The configuration and four acknowledgements were late.
        assert_eq!(model.pauses, 5 * (TRIES - 1));
    }

    #[test]
    fn an_answer_that_comes_after_the_last_try_is_not_waited_for() {
        let mut model = Model::new(0x47);
        model.late = TRIES;
        assert!(!start(&mut model));
        assert_eq!(model.wrote, whole(0x47)[..3]);
    }

    #[test]
    fn the_handler_reads_nothing_when_the_controller_has_nothing() {
        let mut model = Model::new(0x65);
        assert_eq!(take(&mut model), Taken::Nothing);
        assert_eq!((model.status_reads, model.data_reads), (1, 0));
    }

    #[test]
    fn the_handler_takes_one_byte_of_the_keyboard() {
        let mut model = Model::new(0x65);
        model.output.extend([(0x1E, false), (0x9E, false)]);
        assert_eq!(take(&mut model), Taken::Key(0x1E));
        assert_eq!((model.status_reads, model.data_reads), (1, 1));
        assert_eq!(take(&mut model), Taken::Key(0x9E));
        assert_eq!(take(&mut model), Taken::Nothing);
    }

    #[test]
    fn the_handler_reads_a_byte_of_the_mouse_and_throws_it_away() {
        let mut model = Model::new(0x65);
        model.output.extend([(0x08, true), (0x1E, false)]);
        assert_eq!(take(&mut model), Taken::Dropped);
        // It was read: the controller holds the next byte back until then.
        assert_eq!(model.data_reads, 1);
        assert_eq!(take(&mut model), Taken::Key(0x1E));
    }

    #[test]
    fn the_handler_does_not_wait() {
        let mut model = Model::new(0x65);
        model.dead = true;
        // A bus that reads `0xFF` says "full, auxiliary".
        assert_eq!(take(&mut model), Taken::Dropped);
        assert_eq!((model.status_reads, model.data_reads, model.pauses), (1, 1, 0));
    }
}
