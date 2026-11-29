//! The rounding mode a program sets for its 16-bit float conversions
//! (`MODE.FP_ROUND` bits 3:2, by `s_round_mode` or `s_setreg` of
//! `HW_REG_MODE`), followed along the program so a conversion after a change
//! rounds as the console's does.

use crate::gfx10::{Fields, Operand};
use crate::ir::{Inst, Program, reverse_postorder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    /// No MODE write yet: the conversion the translator has always made.
    Default,
    /// Bits 3:2 of `MODE` as written: 0 nearest even, 1 up, 2 down, 3 toward zero.
    Explicit(u8),
    /// Written with a value not known here, or different along the paths in.
    Unknown,
}

/// The mode after `inst`, from `mode` before it.
pub(super) fn after(inst: &Inst, mode: Mode) -> Mode {
    match (inst.name(), &inst.fields) {
        ("s_round_mode", Fields::Sopp { imm }) => Mode::Explicit((imm >> 2 & 3) as u8),
        (
            "s_setreg_imm32_b32" | "s_setreg_b32",
            Fields::Sop {
                src, imm: Some(h), ..
            },
        ) => {
            // hwreg(id, offset, size): only HW_REG_MODE (1) bits 2..3 count.
            let (id, off, size) = (h & 0x3f, h >> 6 & 0x1f, (h >> 11 & 0x1f) + 1);
            if id != 1 || off >= 4 || off + size <= 2 {
                return mode;
            }
            match src.first() {
                Some(&Operand::Literal(x)) if off <= 2 && off + size >= 4 => {
                    Mode::Explicit((x >> (2 - off) & 3) as u8)
                }
                _ => Mode::Unknown,
            }
        }
        _ => mode,
    }
}

/// The mode at the entry of each block; `None` when the program never
/// writes it (every conversion as before).
pub(super) fn block_entries(p: &Program) -> Option<Vec<Mode>> {
    if !p
        .blocks
        .iter()
        .flat_map(|block| &block.insts)
        .any(|inst| after(inst, Mode::Default) != Mode::Default)
    {
        return None;
    }
    let mut entries = vec![None; p.blocks.len()];
    entries[0] = Some(Mode::Default);
    let order = reverse_postorder(&p.blocks);
    loop {
        let mut changed = false;
        for &b in &order {
            let Some(mode) = entries[b] else { continue };
            let mode = p.blocks[b]
                .insts
                .iter()
                .fold(mode, |mode, inst| after(inst, mode));
            for s in p.blocks[b].exit.successors() {
                let next = match entries[s] {
                    None => mode,
                    Some(old) if old == mode => continue,
                    Some(_) => Mode::Unknown,
                };
                if entries[s] != Some(next) {
                    entries[s] = Some(next);
                    changed = true;
                }
            }
        }
        if !changed {
            return Some(
                entries
                    .into_iter()
                    .map(|mode| mode.unwrap_or(Mode::Unknown))
                    .collect(),
            );
        }
    }
}
