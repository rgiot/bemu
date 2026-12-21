use bemu::ga::{RgbLevels, Sync, VideoMode};
use bemu::motherboard::Motherboard;
use bemu::z80::{HasValue, Reg16, Reg8};
use bemu::{debug::Monitor, motherboard::MotherboardBuilder, z80::Z80Flags};
use cpclib_asm::preamble::ListingElement;
use cpclib_asm::preamble::Mnemonic;
use itertools::Itertools;

/// Build a standard machine and fill it with the code  and execute it until arriving to jr $
/// Attention, do not put the code in area where ROMs are activated ...
fn execute_instruction(load: u16, test: &[u8]) -> (Vec<(RgbLevels, Sync)>, Motherboard) {
    let mut motherboard = Motherboard::default();

    // (the Gate Array's mode at power on: the schematic's chip presets mode 1)
    assert_eq!(VideoMode::Mode1, VideoMode::from(motherboard.ga_mode()));
    assert_eq!(VideoMode::Mode1, VideoMode::from(motherboard.ga_next_mode()));

    let res = execute_instruction_in(&mut motherboard, load, test);
    (res, motherboard)
}

fn execute_instruction_in(
    motherboard: &mut Motherboard,
    load: u16,
    test: &[u8],
) -> Vec<(RgbLevels, Sync)> {
    let inst = dbg!(cpclib_asm::disass::disassemble(test));
    motherboard.write_buffer(load, test);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(load);

    match inst[0].mnemonic().unwrap() {
        Mnemonic::Ini
        | Mnemonic::Inir
        | Mnemonic::Ind
        | Mnemonic::Indr
        | Mnemonic::Outi
        | Mnemonic::Otir
        | Mnemonic::Outd
        | Mnemonic::Otdr => {
            motherboard.cpu_mut().reg8_mut(Reg8::B).set(2); // always to loops for sensitive instructions
        }
        _ => {
            motherboard.cpu_mut().reg16_mut(Reg16::Bc).set(2); // always to loops for sensitive instructions
        }
    }

    // execute it until it is finished
    let mut output = Vec::new();
    while motherboard.pc() == load {
        Monitor::monitor(motherboard);
        let mut res = motherboard.execute_next_opcode();
        output.append(&mut res);
    }

    output
}

#[test]
fn timing_nop() {
    let code = dbg!(cpclib_macros::assemble!(
        "
		nop
	"
    ));

    let (output, motherboard) = dbg!(execute_instruction(0x4000, code));

    dbg!(output.len(), motherboard.t_state_counter());

    assert_eq!(motherboard.cpu().reg16(Reg16::Pc).value(), 0x4001);
    assert_eq!(motherboard.t_state_counter().value(), 4);

    assert_eq!(motherboard.t_state_counter().value() % 4, 0);

    assert_eq!(motherboard.nops_counter().value(), 1);

    assert_eq!(output.len(), 16);
}

#[test]
fn timing_call() {
    let code = dbg!(cpclib_macros::assemble!(
        "
		call 0xdead
	"
    ));

    let (output, motherboard) = dbg!(execute_instruction(0x4000, code));

    dbg!(
        output.len(),
        motherboard.t_state_counter(),
        motherboard.nops_counter()
    );

    assert_eq!(motherboard.cpu().reg16(Reg16::Pc).value(), 0xdead);

    assert_eq!(motherboard.nops_counter().value(), 5);
}

#[test]
fn timing_ldd() {
    let code = dbg!(cpclib_macros::assemble!(
        "
		ldd
	"
    ));

    let (output, motherboard) = execute_instruction(0x4000, code);

    dbg!(
        output.len(),
        motherboard.t_state_counter(),
        motherboard.nops_counter()
    );

    assert_eq!(motherboard.nops_counter().value(), 5);
}

#[test]
fn timing_conditional_ret_not_met() {
    let code = dbg!(cpclib_macros::assemble!(
        "
		ret c
	"
    ));

    let mut motherboard = MotherboardBuilder::default().build();
    motherboard
        .cpu_mut()
        .set_flag_off(bemu::z80::Z80Flags::C);
    let output = execute_instruction_in(&mut motherboard, 0x4000, code);

    dbg!(
        output.len(),
        motherboard.t_state_counter(),
        motherboard.nops_counter()
    );

    assert_eq!(motherboard.nops_counter().value(), 2);
}

#[test]
fn timing_conditional_ret_met() {
    let code = dbg!(cpclib_macros::assemble!(
        "
		ret c
	"
    ));

    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.cpu_mut().set_flag_on(bemu::z80::Z80Flags::C);
    let output = execute_instruction_in(&mut motherboard, 0x4000, code);

    dbg!(
        output.len(),
        motherboard.t_state_counter(),
        motherboard.nops_counter()
    );

    assert_eq!(motherboard.nops_counter().value(), 4);
}
// Timing based on https://64nops.wordpress.com/2021/01/13/perfectly-accurate-z80-flags-and-cpc-timing/
// Each unique instruction has been modified to reflect a real use
// Several lines has been modified to allow an appropriate parsing

#[test]
fn test_timing_8_load() {
    let madram = "
	; Mnemonic  | Opcodes       | SZ5H3VNC | NOPs  ; Notes
	ld a,b     |    01rrr'''   | ........ | 1    
	ld a,(hl)   |    01rrr110   | ........ | 2 
	ld a,(ix+n) | DD 01rrr110 n | ........ | 5
	ld a,10      |    00rrr110 n | ........ | 2 
	ld (hl),b   |    01110rrr   | ........ | 2
	ld (ix+n),b | DD 01110rrr n | ........ | 5
	ld (hl),4   |    00110110 n | ........ | 3
	ld a,(bc)   |    0A         | ........ | 2
	ld a,(de)   |    1A         | ........ | 2
	ld a,(nn)   |    3A nn      | ........ | 4
	ld (bc),a   |    02         | ........ | 2
	ld (de),a   |    12         | ........ | 2
	ld (nn),a   |    32 nn      | ........ | 4
	ld i,a      | ED 47         | ........ | 3
	ld r,a      | ED 4F         | ........ | 3
	ld a,i      | ED 57         | SZ503!0. | 3 
	ld a,r      | ED 5F         | SZ503!0. | 3";

    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_16_load() {
    let madram = "
	ld bc,02    |    00rr0001 nn | ........ | 3 
	ld ix,0xa042   | DD 00100001 nn | ........ | 4
	ld hl,(03)  |    2a nn       | ........ | 5
	ld ix,(03)  | DD 2a nn       | ........ | 6 
	ld bc,(03)  | ED 01rr1011 nn | ........ | 6 
	ld (03),hl  |    22 nn       | ........ | 5
	ld (03),ix  | DD 22 nn       | ........ | 6 
	ld (03),bc  | ED 01rr0011 nn | ........ | 6 
	ld sp,hl    |    F9          | ........ | 2
	ld sp,ix    | DD F9          | ........ | 3
	push bc     |    11qq0101    | ........ | 4 
	push ix     | DD 11100101    | ........ | 5
	pop bc      |    11qq0001    | ........ | 3
	pop ix      | DD 11100001    | ........ | 4";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_exchange() {
    let madram = "
	ex de,hl    |    EB | ........ | 1
	ex af,af'   |    08 | ........ | 1
	exx         |    D9 | ........ | 1
	ex (sp),hl  |    E3 | ........ | 6   
	ex (sp),ix  | DD E3 | ........ | 7   
	ldi         | ED A0 | ..!0!!0. | 5   
	ldd         | ED A8 | ..!0!!0. | 5  
	ldir        | ED B0 | ..!0!00. | 11 
	lddr        | ED B8 | ..!0!00. | 11 
	cpi         | ED A1 | SZ!H!!1. | 4   
	cpd         | ED A9 | SZ!H!!1. | 4  	";

    // not tested yet
    let _not_tested_yet = "
	cpir        | ED B1 | SZ!H!!1. | 6 / 4 for last iteration.
	cpdr        | ED B9 | SZ!H!!1. | 6 / 4 for last iteration.
	";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_artihmetic_logic() {
    let madram = "

	add b      |    10000rrr   | SZ5H3V0C | 1 
	add (hl)   |    10000110   | SZ5H3V0C | 2
	add (ix+n) | DD 10000110 n | SZ5H3V0C | 5
	add 3      |    11000110 n | SZ5H3V0C | 2  
	adc b      |    10001rrr   | SZ5H3V0C | 1 
	sub b      |    10010rrr   | SZ5H3V1C | 1 
	sbc b      |    10011rrr   | SZ5H3V1C | 1 
	and b      |    10100rrr   | SZ5H3P00 | 1 
	or b      |    10101rrr   | SZ5H3P00 | 1 
	xor b      |    10110rrr   | SZ5H3P00 | 1 
	cp  b      |    10111rrr   | SZ5H3V1C | 1 
	inc b      |    00rrr100   | SZ5H3V0. | 1 
	inc (hl)   |    00110100   | SZ5H3V0. | 3
	inc (ix+n) | DD 00110100 n | SZ5H3V0. | 6
	dec b      |    00rrr101   | SZ5H3V1. | 1 
	dec (hl)   |    00110101   | SZ5H3V1. | 3
	dec (ix+n) | DD 00110101 n | SZ5H3V1. | 6";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_arithmetic16() {
    let madram = "

	add hl,bc   |    00rr1001 | ..!!!.0C | 3
	add ix,bc   | DD 00rr1001 | ..!!!.0C | 4                  
	adc hl,bc   | ED 01rr1010 | SZ!!!V0C | 4                  
	sbc hl,bc   | ED 01rr0010 | SZ!!!V1C | 4                
	inc bc      |    00rr0011 | ........ | 2                  
	inc ix      | DD 00100011 | ........ | 3                
	dec bc      |    00rr1011 | ........ | 2                  
	dec ix      | DD 00101011 | ........ | 3                  ";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_general_purpose() {
    let madram = "

	daa  |    27 | SZ5H3P.C | 1  
	neg  | ED 44 | SZ5H3V1C | 2  
	cpl  |    2F | ..513.1. | 1  
	ccf  |    3F | ..!!!.0C | 1  
	scf  |    37 | ..!0!.01 | 1
	nop  |    00 | ........ | 1  
	di   |    F3 | ........ | 1  
	ei   |    FB | ........ | 1      
	im 0 | ED 46 | ........ | 2  
	im 1 | ED 56 | ........ | 2 
	im 2 | ED 5E | ........ | 2 ";
    check_madram_timing_and_flags(madram);
    // untested : 	halt |    76 | ........ | 1
}

#[test]
fn test_timing_rotate() {
    let madram = "

	rlca         |       00000111   | ..503.0C | 1  
	rrca         |       00001111   | ..503.0C | 1  
	rla          |       00010111   | ..503.0C | 1 
	rra          |       00011111   | ..503.0C | 1  
	rlc b        |    CB 00000rrr   | SZ503P0C | 2 
	rlc (hl)     |    CB 00000110   | SZ503P0C | 4
	rlc (ix+n)   | DD CB 00000110 n | SZ503P0C | 7
	rlc (iy+n),a | DD CB 00000rrr n | SZ503P0C | 7 
	rrc b        |    CB 00001rrr   | SZ503P0C | 2  
	rl b         |    CB 00010rrr   | SZ503P0C | 2  
	rr b         |    CB 00011rrr   | SZ503P0C | 2  
	sla b        |    CB 00100rrr   | SZ503P0C | 2  
	sra b        |    CB 00101rrr   | SZ503P0C | 2  
	sl1 b        |    CB 00110rrr   | SZ503P0C | 2  
	srl b        |    CB 00111rrr   | SZ503P0C | 2  
	rld          |    ED 6F         | SZ503P0. | 5 
	rrd          |    ED 67         | SZ503P0. | 5 ";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_bit() {
    let madram = "

	bit n,c        |    CB   01bbbrrr | !Z513Z0. | 2 
	bit n,(hl)     |    CB   01bbb110 | !Z!1!Z0. | 3
	bit n,(ix+n)   | DD CB n 01bbb110 | !Z!1!Z0. | 6
	res n,c        |    CB   10bbbrrr | ........ | 2
	res n,(hl)     |    CB   10bbb110 | ........ | 4
	res n,(ix+n)   | DD CB n 10bbb110 | ........ | 7
	res n,(ix+n),c | DD CB n 10bbbrrr | ........ | 7 
	set n,c        |    CB   11bbbrrr | ........ | 2
	set n,(hl)     |    CB   11bbb110 | ........ | 4
	set n,(ix+n)   | DD CB n 11bbb110 | ........ | 7
	set n,(ix+n),c | DD CB n 11bbbrrr | ........ | 7";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_jump() {
    let madram = "

	jp nn       |    11000011 nn  | ........ | 3
	jp c,nn   |    11ccc010 nn  | ........ | 3 
	jp hl       |    E9           | ........ | 1 
	jp ix       | DD E9           | ........ | 2	
	jr 0x4002        |    00011000 n-2 | ........ | 3 
	jr c,0x4002    |    001cc000 n-2 | ........ | 3 
	djnz 0x4002      |    00010000 n-2 | ........ | 4 
	call nn     |    11001101 nn  | ........ | 5
	call c,1 |    11ccc100 nn  | ........ | 5 
	rst 0     |    11ttt111     | ........ | 4
	ret         |    11001001     | ........ | 3
	ret c     |    11ccc000     | ........ | 4
	reti        | ED 4D           | ........ | 4 
	retn        | ED 45           | ........ | 4 ";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_input() {
    let madram = "

	in a,(n)  |    11011011 n | ........ | 3 
	in b,(C)  | ED 01rrr000   | SZ503P0. | 4 
	in 0,(C)  | ED 01110000   | SZ503P0. | 4
	ini       | ED A2         | !!!!!!!! | 5 
	ind       | ED AA         | !!!!!!!! | 5 
	inir      | ED B2         | !!!!!!!! | 11
	indr      | ED BA         | !!!!!!!! | 11
	out (n),a |    11010011 n | ........ | 3 
	out (C),b | ED 01rrr001   | ........ | 4 
	out (C),0 | ED 01110001   | ........ | 4 
	outi      | ED A3         | !!!!!!!! | 5 
	outd      | ED AB         | !!!!!!!! | 5 
	otir      | ED B3         | !!!!!!!! | 11
	otdr      | ED BB         | !!!!!!!! | 11";
    check_madram_timing_and_flags(madram);
}

#[test]
fn test_timing_any() {
    let madram = "
	";
    check_madram_timing_and_flags(madram);
}

fn check_madram_timing_and_flags(content: &str) {
    for (code, timing, flags) in content
        .split("\n")
        .skip(2) // skip header
        .map(|line| {
            let fields = line.split("|").collect_vec();
            (
                fields[0],                                  // opcode
                fields[3].trim().parse::<usize>().unwrap(), // timing
                fields[2].trim(),                           // flags
            )
        })
    {
        println!("{} / {} / {}", code, timing, flags);
        let binary = dbg!(cpclib_asm::assemble(&format!(
            " org 0x4000\n {}",
            code.replace("nn", "0xdead")
                .replace("n", "0x01")
                .replace("a0x01d", "and") // fix broken replace
                .replace("i0x01c", "inc")
                .replace("0x01eg", "neg")
                .replace("0x01op", "nop")
                .replace("dj0x01z", "djnz")
                .replace("ret0x01", "retn")
                .replace("i0x01", "in")
        ))
        .unwrap());
        let output = execute_instruction(0x4000, &binary);

        let motherboard = output.1;
        assert_eq!(
            motherboard.nops_counter().value(),
            timing,
            "Erroneous timing"
        );

        for (flag, code) in itertools::zip(
            [
                Z80Flags::S,
                Z80Flags::Z,
                Z80Flags::X,
                Z80Flags::H,
                Z80Flags::Y,
                Z80Flags::P,
                Z80Flags::N,
                Z80Flags::C,
            ],
            flags.chars(),
        ) {
            match code {
                '.' => { /* TODO: check the flag has not changed */ }
                '!' => { /* XXX: xe cannot test anything there */ }
                '0' => {
                    assert!(
                        !motherboard.cpu().get_flag(flag),
                        "{:#?} is wrongly set",
                        flag
                    )
                }
                '1' => {
                    assert!(
                        motherboard.cpu().get_flag(flag),
                        "{:#?} is wrong unset",
                        flag
                    )
                }
                _ => { /* we need instraction specific tests there */ }
            }
        }
    }
}
/// `IN A,(C)` is a 4 us instruction like every other `IN r,(C)` (only
/// `IN A,(n)` is 3 us). It used to be 3 us, which made the usual
/// `ld b,&f5 : in a,(c) : rra : jr nc,...` VSYNC wait - and Shaker's
/// frame-locked tests - one microsecond per poll too fast.
#[test]
fn timing_in_a_c_is_four_us() {
    check_madram_timing_and_flags(
        "
	in a,(C)  | ED 78         | SZ503P0. | 4
	in a,(n)  |    11011011 n | ........ | 3 ",
    );
}

/// Duration in T-states (CPC rounding) of a single instruction: the Z80 ends it on its last
/// T-state, and the next opcode fetch waits for the Gate Array to the end of that microsecond.
fn instruction_t_states(code: &[u8]) -> usize {
    let (_, motherboard) = execute_instruction(0x4000, code);
    motherboard.t_state_counter().value().div_ceil(4) * 4
}

#[test]
fn timing_ld_sp_nn_is_three_us() {
    assert_eq!(instruction_t_states(&[0x31, 0x34, 0x12]), 3 * 4, "LD SP,nn");
    assert_eq!(instruction_t_states(&[0x01, 0x34, 0x12]), 3 * 4, "LD BC,nn");
}

#[test]
fn timing_ld_sp_mem_is_six_us() {
    // six memory cycles (ED, opcode, nn lo, nn hi, data lo, data hi)
    assert_eq!(
        instruction_t_states(&[0xed, 0x7b, 0x00, 0x50]),
        6 * 4,
        "LD SP,(nn)"
    );
    assert_eq!(
        instruction_t_states(&[0xed, 0x4b, 0x00, 0x50]),
        6 * 4,
        "LD BC,(nn)"
    );
}

#[test]
fn timing_ld_sp_hl_is_two_us() {
    assert_eq!(instruction_t_states(&[0xf9]), 2 * 4, "LD SP,HL");
}
