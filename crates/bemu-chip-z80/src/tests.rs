//! The unit tests of the Z80: its pins T-state by T-state on a few instructions. (The whole
//! instruction set is run by `bench.rs`, and by the tests of the workspace.)

use super::*;

#[test]
fn one_byte_instructions_without_memory_access() {
    let mut cpu = Z80::default();
    let mut spared = |prefix, op| {
        cpu.instr_prefix = prefix;
        cpu.instr_op = op;
        cpu.last_instruction_is_one_byte_without_memory_access()
    };
    // HALT, NOP, INC A, EX DE,HL, JP (HL), DI
    for op in [0x76, 0x00, 0x3c, 0xeb, 0xe9, 0xf3] {
        assert!(spared(OpcodePrefix::None, op), "&{op:02X}");
    }
    // LD (DE),A, LD A,(HL), PUSH HL, POP HL, RET, RST &38, EX (SP),HL, LD A,n, DJNZ, JP nn
    for op in [0x12, 0x7e, 0xe5, 0xe1, 0xc9, 0xff, 0xe3, 0x3e, 0x10, 0xc3] {
        assert!(!spared(OpcodePrefix::None, op), "&{op:02X}");
    }
    assert!(!spared(OpcodePrefix::Ed, 0x44), "NEG");
}

#[test]
fn test_pins_indices() {
    assert_eq!(Z80Pin::A11 as u64, 1 << 0);
    assert_eq!(Z80Pin::A12 as u64, 1 << 1);
    assert_eq!(Z80Pin::A13 as u64, 1 << 2);
}

#[test]
fn test_pins() {
    let mut cpu = Z80::default();
    cpu.set_address_on_pins(0x7F00);
    assert_eq!(cpu.get_address_from_pins(), 0x7F00);
}

/// The buses written and read in one operation are the pins the generic helpers of
/// `Chip` write and read one at a time: every address and every byte, the other pins all
/// low then all high, the previous state of the pins left alone.
#[test]
fn the_buses_in_one_operation_are_the_pins_one_at_a_time() {
    for others in [0u64, u64::MAX] {
        let mut cpu = Z80::default();
        let mut reference = Z80::default();
        for address in 0..=u16::MAX {
            cpu.pins = (0x1234_5678_9abc_def0, others).into();
            reference.pins = cpu.pins;
            cpu.set_address_on_pins(address);
            reference.set_value_in_pins(address, Z80::pins_address());
            assert_eq!(cpu.pins, reference.pins, "address {address:#06x}");
            assert_eq!(cpu.get_address_from_pins(), address);
            assert_eq!(reference.get_value_from_pins(Z80::pins_address()), address);
        }
        for byte in 0..=u8::MAX {
            cpu.pins = (0x1234_5678_9abc_def0, others).into();
            reference.pins = cpu.pins;
            cpu.set_data_on_pins(byte);
            reference.set_value_in_pins(byte, Z80::pins_data());
            assert_eq!(cpu.pins, reference.pins, "byte {byte:#04x}");
            assert_eq!(cpu.get_data_from_pins(), byte);
            assert_eq!(reference.get_8bit_value_from_pins(Z80::pins_data()), byte);
        }
    }
}

#[test]
fn test_registers() {
    let mut a = crate::Register8::default();
    let mut b = crate::Register8::default();

    a.set(1);
    b.set(2);

    assert_eq!(1, a.get());
    assert_eq!(2, b.get());

    a.add(b.get());
    assert_eq!(3, a.get());
}

#[test]
fn test_registers_in_cpu() {
    let mut cpu = Z80::default();
    cpu.reg8_mut(Reg8::A).set(1);
    cpu.reg8_mut(Reg8::B).set(2);

    assert_eq!(cpu.reg8(Reg8::A).get(), 1);
    assert_eq!(cpu.reg8(Reg8::B).get(), 2);

    let val = cpu.reg8(Reg8::B).get();
    cpu.reg8_mut(Reg8::A).add(val);
    assert_eq!(cpu.reg8(Reg8::A).get(), 3);
}

#[test]
fn test_nop_FetchOpcode() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);
    test_byte_FetchOpcode(&mut cpu, 0x00);
}

#[test]
fn test_xora_FetchOpcode() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);
    cpu.reg8_mut(Reg8::A).set(0xff);

    assert_eq!(cpu.reg8(Reg8::A).get(), 0xff);
    test_byte_FetchOpcode(&mut cpu, 0xaf);
    assert_eq!(cpu.reg8(Reg8::A).get(), 0x00);
}

#[test]
fn test_add_e_FetchOpcode() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);
    cpu.reg8_mut(Reg8::A).set(0x01);
    cpu.reg8_mut(Reg8::E).set(0x10);

    assert_eq!(cpu.reg8(Reg8::A).get(), 0x01);
    assert_eq!(cpu.reg8(Reg8::E).get(), 0x10);
    test_byte_FetchOpcode(&mut cpu, 0x83);
    assert_eq!(cpu.reg8(Reg8::A).get(), 0x11);
}

#[test]
fn test_ld_l_1() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);
    cpu.reg8_mut(Reg8::L).set(0xff);
    test_byte_FetchOpcode2(&mut cpu, 0x2e, 0x01);
    assert_eq!(cpu.reg8(Reg8::L).get(), 0x01);
}

#[test]
fn test_ld_nn_a() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);
    cpu.reg8_mut(Reg8::A).set(0xff);

    idle_bus(&mut cpu);

    // Get opcode
    assert_eq!(cpu.next_state, MCycle::NEW_OPCODE);
    cpu.tick();
    cpu.set_data_on_pins(0x32);
    cpu.tick();
    cpu.tick();
    cpu.tick();

    assert_eq!(
        &OpcodePrefix::None.opcode_information(0x32),
        cpu.opcode_information.as_ref().unwrap()
    );

    assert_eq!(
        cpu.opcode_information
            .as_ref()
            .unwrap()
            .nb_additional_opcode_bytes,
        2
    );

    assert_eq!(
        cpu.opcode_information.as_ref().unwrap().nb_bytes_to_write,
        1
    );

    // Get address
    assert_eq!(
        cpu.next_state,
        MCycle::FetchOpcode(TState::T1, 1, OpcodePrefix::None)
    );
    // (an operand byte: a memory read, three T-states)
    cpu.tick();
    cpu.set_data_on_pins(0x12);
    cpu.tick();
    cpu.tick();

    assert_eq!(cpu.reg8(Reg8::Z).get(), 0x12);

    assert_eq!(
        cpu.next_state,
        MCycle::FetchOpcode(TState::T1, 2, OpcodePrefix::None)
    );
    cpu.tick();
    cpu.set_data_on_pins(0x34);
    cpu.tick();
    cpu.tick();

    assert_eq!(cpu.reg8(Reg8::W).get(), 0x34);
    assert_eq!(cpu.reg16(Reg16::Wz).get(), 0x3412);

    // Execute the single write cycle for LD (nn),A
    assert_eq!(cpu.next_state, MCycle::Write(TState::T1, 0));
    cpu.tick();
    assert_eq!(cpu.get_address_from_pins(), 0x3412);
    assert!(!cpu.get_pin(Z80Pin::Neg_MREQ));
    assert!(cpu.get_pin(Z80Pin::Neg_WR));
    cpu.tick();
    assert_eq!(cpu.get_data_from_pins(), 0xff);
    assert!(!cpu.get_pin(Z80Pin::Neg_MREQ));
    assert!(!cpu.get_pin(Z80Pin::Neg_WR));
    cpu.tick();

    //next opcode

    assert_eq!(cpu.next_state, MCycle::NEW_OPCODE);
}

#[test]
fn test_inc_ixl() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);
    cpu.reg8_mut(Reg8::Ixl).set(0xff);
    test_byte_FetchOpcode_prefix(&mut cpu, 0xdd, 0x2c);
    assert_eq!(cpu.reg8(Reg8::Ixl).get(), 0x00);
}

#[test]
fn test_xor_mem_hl_FetchOpcode() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);
    cpu.reg8_mut(Reg8::A).set(0xff);

    assert_eq!(cpu.reg8(Reg8::A).get(), 0xff);
    test_byte_FetchOpcodeRead(&mut cpu, 0xae, 0xff);
    assert_eq!(cpu.reg8(Reg8::A).get(), 0x00);
}

#[test]
fn test_lut() {
    assert_eq!(
        OpcodePrefix::None
            .opcode_information(0x00)
            .nb_additional_opcode_bytes,
        0
    );

    // ld a, (nnnn)
    let desc = dbg!(OpcodePrefix::None.opcode_information(0b00111010));
    assert_eq!(desc.nb_additional_opcode_bytes, 2);
    assert_eq!(desc.nb_bytes_to_read, 1);

    // ld l, nn
    let desc = dbg!(OpcodePrefix::None.opcode_information(0x2e));
    assert_eq!(desc.nb_additional_opcode_bytes, 1);

    // ld (nn), a
    let desc = dbg!(OpcodePrefix::None.opcode_information(0x32));
    assert_eq!(desc.nb_additional_opcode_bytes, 2);
    assert_eq!(desc.nb_bytes_to_write, 1);
}

#[test]
fn test_ld_a_mem_FetchOpcode() {
    let mut cpu = Z80::default();
    cpu.pc.set(0x1234);

    idle_bus(&mut cpu);

    assert_eq!(cpu.next_state, MCycle::NEW_OPCODE);

    cpu.reg8_mut(Reg8::A).set(0x12);
    assert_eq!(cpu.reg8(Reg8::A).get(), 0x12);

    cpu.tick();
    cpu.set_data_on_pins(0b00111010);
    cpu.tick();
    cpu.tick();
    cpu.tick();

    // (the operand bytes and the read: memory cycles of three T-states)
    cpu.tick();
    cpu.set_data_on_pins(0xff);
    cpu.tick();
    cpu.tick();

    cpu.tick();
    cpu.set_data_on_pins(0xff);
    cpu.tick();
    cpu.tick();

    cpu.tick();
    cpu.set_data_on_pins(0x34);
    cpu.tick();
    cpu.tick();

    assert_eq!(cpu.reg8(Reg8::A).get(), 0x34);
}

fn force_front(cpu: &mut Z80) {
    cpu.set_pin(Z80Pin::Neg_CLK, false);
    cpu.save_pins_state();
    cpu.set_pin(Z80Pin::Neg_CLK, true);
}

/// The clock up, the bus between two cycles: every control pin high, /WAIT included.
fn idle_bus(cpu: &mut Z80) {
    force_front(cpu);
    for pin in [
        Z80Pin::Neg_MREQ,
        Z80Pin::Neg_RD,
        Z80Pin::Neg_WAIT,
        Z80Pin::Neg_M1,
        Z80Pin::Neg_RFSH,
        Z80Pin::Neg_IORQ,
        Z80Pin::Neg_WR,
    ] {
        cpu.set_pin(pin, true);
    }
}

/// The six control pins the Z80 drives, in one line: the ones named are active (low), the
/// others are not.
macro_rules! assert_bus {
    ($cpu:expr; $($active:ident),*) => {{
        let active: &[Z80Pin] = &[$(Z80Pin::$active),*];
        for pin in [
            Z80Pin::Neg_MREQ,
            Z80Pin::Neg_M1,
            Z80Pin::Neg_RD,
            Z80Pin::Neg_IORQ,
            Z80Pin::Neg_WR,
            Z80Pin::Neg_RFSH,
        ] {
            assert_eq!($cpu.get_pin(pin), !active.contains(&pin), "{pin:?}");
        }
    }};
}

/// The fetch of one byte at `address`, the Gate Array holding /WAIT for a T-state on its T2:
/// the pins and the state on each T-state. `nb` is 0 for an opcode or a prefix (an M1 cycle
/// of four T-states, the last one decoding or executing), 1 for an operand (an ordinary
/// read of three).
fn fetch(cpu: &mut Z80, byte: u8, address: u16, nb: u8, prefix: OpcodePrefix) {
    let at = |t| MCycle::FetchOpcode(t, nb, prefix);
    let check_bus = |cpu: &Z80| {
        if nb == 0 {
            assert_bus!(cpu; Neg_MREQ, Neg_M1, Neg_RD);
        } else {
            // the operand is an ordinary read: no /M1
            assert_bus!(cpu; Neg_MREQ, Neg_RD);
        }
    };

    assert_eq!(cpu.next_state, at(TState::T1));
    cpu.tick();
    assert_eq!(cpu.get_address_from_pins(), address);
    assert_eq!(cpu.pc.get(), address + 1);
    check_bus(cpu);
    assert_eq!(cpu.next_state, at(TState::T2));

    // GA set wait
    cpu.set_pin(Z80Pin::Neg_WAIT, false);
    cpu.tick();
    assert_eq!(cpu.pc.get(), address + 1);
    assert_eq!(cpu.next_state, at(TState::T2));
    check_bus(cpu);

    // Byte is available
    cpu.set_pin(Z80Pin::Neg_WAIT, true);
    cpu.set_data_on_pins(byte);
    cpu.tick();
    assert_eq!(cpu.next_state, at(TState::T3));

    // (the operand byte is a memory read: its T3 ends it)
    cpu.tick();
    if nb == 0 {
        assert_eq!(cpu.next_state, at(TState::T4));
        cpu.tick();
    }
}

fn test_byte_FetchOpcode(cpu: &mut Z80, byte: u8) {
    let pc_base = cpu.reg16(Reg16::Pc).get();
    idle_bus(cpu);
    assert!(cpu.is_activated());

    fetch(cpu, byte, pc_base, 0, OpcodePrefix::None);
    assert_eq!(cpu.next_state, MCycle::NEW_OPCODE);
}

fn test_byte_FetchOpcodeRead(cpu: &mut Z80, byte: u8, data: u8) {
    let pc_base = cpu.reg16(Reg16::Pc).get();
    idle_bus(cpu);

    fetch(cpu, byte, pc_base, 0, OpcodePrefix::None); // execute
    assert_eq!(cpu.next_state, MCycle::Read(TState::T1, 0));

    // TODO add assertions there
    cpu.tick();
    cpu.set_data_on_pins(data);
    cpu.tick();
    cpu.tick();
    cpu.tick();
}

fn test_byte_FetchOpcode2(cpu: &mut Z80, byte1: u8, byte2: u8) {
    let pc_base = cpu.reg16(Reg16::Pc).get();
    idle_bus(cpu);

    fetch(cpu, byte1, pc_base, 0, OpcodePrefix::None);
    fetch(cpu, byte2, pc_base + 1, 1, OpcodePrefix::None);
    assert_eq!(cpu.next_state, MCycle::NEW_OPCODE);
}

fn test_byte_FetchOpcode_prefix(cpu: &mut Z80, byte1: u8, byte2: u8) {
    let prefix = match byte1 {
        0xdd => OpcodePrefix::Dd,
        _ => unimplemented!(),
    };

    let pc_base = cpu.reg16(Reg16::Pc).get();
    idle_bus(cpu);

    fetch(cpu, byte1, pc_base, 0, OpcodePrefix::None);
    fetch(cpu, byte2, pc_base + 1, 0, prefix);
    assert_eq!(cpu.next_state, MCycle::NEW_OPCODE);
}

#[test]
fn registers_operation() {
    let mut r16 = crate::Register16::default();
    assert_eq!(r16.value(), 0);

    r16.set(0xffff);
    assert_eq!(r16.value(), 0xffff);

    r16.add(1);
    assert_eq!(r16.value(), 0);

    r16.inc();
    assert_eq!(r16.value(), 1);
}

/// /RESET clears I and R, and nothing begun before it is left to do.
#[test]
fn a_reset_forgets_what_was_begun() {
    let mut cpu = Z80::default();
    cpu.reset();
    let (i, r) = (cpu.i.value(), cpu.r.value());
    cpu.i.set(0x12);
    cpu.r.set(0x34);
    cpu.nmi_pending = true;
    cpu.interruption_received = true;
    cpu.ei_shadow = 1;
    cpu.reset();
    assert_eq!((cpu.i.value(), cpu.r.value()), (i, r));
    assert_eq!((i, r), (0, 0));
    assert!(!cpu.nmi_pending && !cpu.interruption_received && cpu.ei_shadow == 0);
}
