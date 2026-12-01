//! The Workbench's probe (docs/12 section 9.5).

use sk_desk::copies::Copies;
use sk_desk::probe::{Probe, Registers};
use stillkey_abi::Status;
use stillkey_abi::diag::REGISTERS_SIZE;

fn lines(copies: &mut Copies) -> Vec<String> {
    let mut out = Vec::new();
    let mut now = 0;
    while !copies.is_empty() {
        while let Some(text) = copies.next(now) {
            out.push(text.as_str().to_string());
        }
        now += 1000;
    }
    out
}

#[test]
fn only_the_kernel_s_refusal_for_want_of_the_right_is_denied() {
    assert_eq!(Registers::of(Status::AccessDenied.as_return()), Registers::Denied);
    assert_eq!(Registers::of(REGISTERS_SIZE as u64), Registers::Read);
    // A crash without registers, a call that failed in another way, and a
    // count that is not that of the registers.
    let neither = [
        Status::NotFound.as_return(),
        Status::BadHandle.as_return(),
        Status::WrongType.as_return(),
        Status::InvalidArgs.as_return(),
        0,
        8,
        REGISTERS_SIZE as u64 - 8,
        REGISTERS_SIZE as u64 + 8,
    ];
    for ret in neither {
        assert_eq!(Registers::of(ret), Registers::None, "{ret:#x}");
    }
    assert_eq!([Registers::Denied.word(), Registers::Read.word(), Registers::None.word()], ["denied", "read", "none"]);
}

#[test]
fn the_probe_counts_its_calls_and_says_so_in_one_line() {
    let mut probe = Probe::new();
    for _ in 0..8197 {
        probe.call(false);
    }
    let mut copies = Copies::new("SK:WORKBENCH");
    probe.report(Registers::Denied, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:WORKBENCH:PROBE ok=0 tried=8197 registers=denied"]);

    // A call that gave bytes of a file is counted as one that did.
    probe.call(true);
    probe.call(false);
    probe.report(Registers::Read, &mut copies);
    probe.report(Registers::None, &mut copies);
    assert_eq!(
        lines(&mut copies),
        ["SK:WORKBENCH:PROBE ok=1 tried=8199 registers=read", "SK:WORKBENCH:PROBE ok=1 tried=8199 registers=none"]
    );
}
