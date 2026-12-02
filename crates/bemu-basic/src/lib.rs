//! BASIC and AMSDOS: the BASIC program in memory (listed, loaded, tokenised), the AMSDOS files,
//! the media opened by their content, the keys typed into the CPC (the typist) and the commands
//! that start a disc or a tape by themselves (autorun).

pub mod basic_program;
pub mod amsdos_file;
pub mod open_media;
pub mod typist;
pub mod autorun;
